mod score;

use pulsar_motion::Extractor;
use score::{Expect, Score};

const IMPACT: usize = 7;
const ENERGY: usize = 3;

fn run(name: &str) -> (Vec<[u8; 10]>, Expect) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    let fixture = |ext: &str| {
        let path = format!("{dir}{name}.{ext}");
        std::fs::read_to_string(&path)
            .or_else(|_| std::fs::read_to_string(runfile(name, ext)))
            .unwrap_or_else(|e| panic!("{path}: {e}"))
    };
    let score = Score::parse(&fixture("score"));
    let expect = Expect::parse(&fixture("expect"));
    let mut extractor = Extractor::default();
    assert!(extractor.configure(score.rate, 2, 16));
    let mut frames = Vec::new();
    for chunk in score.s16_stereo().chunks(4 * 480) {
        extractor.push(chunk, |h| frames.push(h.controls));
    }
    (frames, expect)
}

fn runfile(name: &str, ext: &str) -> String {
    format!("projects/station/pulsar/satellite/crates/pulsar-motion/tests/fixtures/{name}.{ext}")
}

fn impacts_ms(frames: &[[u8; 10]]) -> Vec<u32> {
    frames
        .iter()
        .enumerate()
        .filter(|(_, f)| f[IMPACT] > 0)
        .map(|(i, _)| (i as u32 + 1) * 10)
        .collect()
}

#[test]
fn kicks_become_impacts_on_time() {
    let (frames, expect) = run("four-on-the-floor");
    assert_eq!(frames.len(), 400);
    let got = impacts_ms(&frames);
    for want in &expect.impacts {
        assert!(
            got.iter().any(|g| g.abs_diff(*want) <= expect.tolerance),
            "no impact near {want} ms in {got:?}"
        );
    }
    assert!(
        got.iter().all(|g| *g < expect.quiet_after),
        "impact after silence: {got:?}"
    );
    let loud = frames[200][ENERGY];
    let quiet = frames[395][ENERGY];
    assert!(loud > quiet, "energy {loud} then {quiet}");
}

#[test]
fn silence_stays_still() {
    let (frames, expect) = run("silence");
    assert_eq!(frames.len(), 200);
    assert_eq!(impacts_ms(&frames), expect.impacts);
    assert!(frames.iter().all(|f| f[..7].iter().all(|v| *v == 0)));
}
