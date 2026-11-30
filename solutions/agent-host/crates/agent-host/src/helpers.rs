use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use crate::config::{FeatureHelpers, ProcessConfig};

const LIST_TIMEOUT: Duration = Duration::from_secs(30);

#[must_use]
pub fn enabled_features(listing: &str) -> Vec<String> {
    listing
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            match fields.as_slice() {
                [name, .., "true"] => Some((*name).to_owned()),
                _ => None,
            }
        })
        .collect()
}

#[must_use]
pub fn missing_helpers(listing: &str, helpers: &FeatureHelpers, bin_dir: &Path) -> Vec<PathBuf> {
    enabled_features(listing)
        .iter()
        .filter_map(|feature| helpers.helpers.get(feature))
        .map(|name| bin_dir.join(name))
        .filter(|path| !path.is_file())
        .collect()
}

pub async fn verify(process: &ProcessConfig, default_dir: &Path) -> Result<(), String> {
    let Some(helpers) = &process.feature_helpers else {
        return Ok(());
    };
    let mut command = crate::process::command(process, &helpers.list_args, default_dir);
    command.stdin(Stdio::null());
    let output = tokio::time::timeout(LIST_TIMEOUT, command.output())
        .await
        .map_err(|_| "feature list timed out".to_owned())?
        .map_err(|error| format!("feature list: {error}"))?;
    if !output.status.success() {
        return Err(format!("feature list exited with {}", output.status));
    }
    let listing = String::from_utf8_lossy(&output.stdout);
    let bin_dir = process
        .program
        .parent()
        .map_or_else(PathBuf::new, Path::to_path_buf);
    let missing = missing_helpers(&listing, helpers, &bin_dir);
    if missing.is_empty() {
        return Ok(());
    }
    let paths: Vec<String> = missing
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    Err(format!(
        "enabled CLI features need missing helper executables: {}",
        paths.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = "apply_patch_freeform  stable  true\ncode_mode_host        stable  true\nweb_search            beta    false\n";

    fn helpers() -> FeatureHelpers {
        FeatureHelpers {
            list_args: vec!["features".into(), "list".into()],
            helpers: [
                ("code_mode_host".to_owned(), "mode-host".to_owned()),
                ("web_search".to_owned(), "search-helper".to_owned()),
            ]
            .into_iter()
            .collect(),
        }
    }

    #[test]
    fn enabled_features_reads_last_column() {
        assert_eq!(
            enabled_features(LISTING),
            vec!["apply_patch_freeform", "code_mode_host"]
        );
    }

    #[test]
    fn missing_helper_of_enabled_feature_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let missing = missing_helpers(LISTING, &helpers(), dir.path());
        assert_eq!(missing, vec![dir.path().join("mode-host")]);
    }

    #[test]
    fn present_helper_and_disabled_feature_pass() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("mode-host"), b"").unwrap();
        assert!(missing_helpers(LISTING, &helpers(), dir.path()).is_empty());
    }

    #[tokio::test]
    async fn verify_runs_the_listing_and_fails_on_missing_helper() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("cli");
        std::fs::write(
            &program,
            "#!/bin/sh\nprintf 'code_mode_host stable true\\n'\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut process: ProcessConfig = serde_json::from_value(serde_json::json!({
            "program": program,
            "feature_helpers": {
                "list_args": ["features", "list"],
                "helpers": { "code_mode_host": "mode-host" },
            },
        }))
        .unwrap();
        let error = verify(&process, dir.path()).await.unwrap_err();
        assert!(error.contains("mode-host"), "{error}");
        std::fs::write(dir.path().join("mode-host"), b"").unwrap();
        verify(&process, dir.path()).await.unwrap();
        process.feature_helpers = None;
        verify(&process, dir.path()).await.unwrap();
    }
}
