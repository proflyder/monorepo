use std::path::PathBuf;
use std::sync::OnceLock;

use home_telemetry::{LevelFilter, TelemetryBuilder};
use tempfile::TempDir;

struct Recording {
    folder: TempDir,
}

static RECORDING: OnceLock<Recording> = OnceLock::new();

fn file() -> PathBuf {
    let recording = RECORDING.get_or_init(|| {
        let folder = tempfile::tempdir().expect("folder");
        TelemetryBuilder::new()
            .with_max_level(LevelFilter::DEBUG)
            .with_json()
            .with_file(folder.path().join("log"))
            .init()
            .expect("logs");
        Recording { folder }
    });
    recording.folder.path().join("log")
}

pub fn record() {
    file();
}

#[must_use]
pub fn recorded() -> Vec<u8> {
    std::fs::read(file()).expect("log")
}
