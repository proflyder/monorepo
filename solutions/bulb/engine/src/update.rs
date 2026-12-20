use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const REGISTRY: &str = "https://ghcr.io";
pub const ENGINE_IMAGE: &str = "ghcr.io/proflyder/bulb-engine-windows";
pub const ENGINE_FILE: &str = "bulb-engine.exe";
pub const SUMS_FILE: &str = "SHA256SUMS";
pub const STATE_SUFFIX: &str = "release.json";
pub const TITLE_ANNOTATION: &str = "org.opencontainers.image.title";
pub const MAX_ARTIFACT_BYTES: u64 = 256 * 1024 * 1024;
pub const PROBATION_SUFFIX: &str = "probation.json";
pub const REJECTED_SUFFIX: &str = "rejected.json";
pub const MAX_PROBATION_STARTS: u32 = 3;
pub const HEALTHY_AFTER: Duration = Duration::from_secs(10 * 60);
const HTTP_TIMEOUT: Duration = Duration::from_secs(60);
pub const ATTESTATIONS_API: &str = "https://api.github.com/repos/proflyder/monorepo/attestations";
pub const PROVENANCE_PREDICATE: &str = "https://slsa.dev/provenance/v1";
pub const SOURCE_REPOSITORY: &str = "https://github.com/proflyder/monorepo";
pub const RELEASE_REF: &str = "refs/heads/develop";
pub const RELEASE_WORKFLOWS: &[&str] = &[
    ".github/workflows/deploy-home.yml",
    ".github/workflows/deploy-services.yml",
];

pub type Version = (u64, u64, u64);

#[must_use]
pub fn parse_version(tag: &str) -> Option<Version> {
    let mut parts = tag
        .trim()
        .strip_prefix('v')
        .unwrap_or(tag.trim())
        .split('.');
    let mut next = || -> Option<u64> {
        let part = parts.next()?;
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    };
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

#[must_use]
pub fn newest(tags: &[String]) -> Option<(String, Version)> {
    tags.iter()
        .filter_map(|tag| parse_version(tag).map(|v| (tag.clone(), v)))
        .max_by_key(|(_, v)| *v)
}

#[must_use]
pub fn checksum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.trim().split_once(char::is_whitespace)?;
        let file = file.trim_start().trim_start_matches('*');
        (file == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[derive(Debug, Deserialize)]
pub struct Layer {
    pub digest: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub annotations: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct Manifest {
    pub layers: Vec<Layer>,
}

impl Manifest {
    #[must_use]
    pub fn layer(&self, title: &str) -> Option<&Layer> {
        self.layers.iter().find(|layer| {
            layer.annotations.get(TITLE_ANNOTATION).map(String::as_str) == Some(title)
        })
    }
}

pub fn verify_blob(bytes: &[u8], digest: &str) -> anyhow::Result<()> {
    let expected = digest
        .strip_prefix("sha256:")
        .context("only sha256 blob digests are accepted")?;
    let actual = sha256_hex(bytes);
    if actual != expected {
        bail!("blob digest mismatch: expected {expected}, got {actual}");
    }
    Ok(())
}

pub fn verify_artifact(bytes: &[u8], sums: &str, name: &str) -> anyhow::Result<String> {
    let expected =
        checksum_for(sums, name).with_context(|| format!("{SUMS_FILE} has no entry for {name}"))?;
    let actual = sha256_hex(bytes);
    if actual != expected {
        bail!("{name} checksum mismatch: {SUMS_FILE} says {expected}, download is {actual}");
    }
    Ok(actual)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    pub version: String,
    pub sha256: String,
}

fn sibling(target: &Path, suffix: &str) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(suffix);
    target.with_file_name(name)
}

#[must_use]
pub fn state_path(target: &Path) -> PathBuf {
    sibling(target, STATE_SUFFIX)
}

#[must_use]
pub fn probation_path(target: &Path) -> PathBuf {
    sibling(target, PROBATION_SUFFIX)
}

#[must_use]
pub fn rejected_path(target: &Path) -> PathBuf {
    sibling(target, REJECTED_SUFFIX)
}

#[must_use]
pub fn bad_path(target: &Path) -> PathBuf {
    sibling(target, "bad")
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probation {
    pub version: String,
    pub previous: Option<Installed>,
    pub starts: u32,
}

#[must_use]
pub fn read_probation(target: &Path) -> Option<Probation> {
    serde_json::from_slice(&std::fs::read(probation_path(target)).ok()?).ok()
}

#[must_use]
pub fn read_rejected(target: &Path) -> Option<String> {
    let rejected: Installed =
        serde_json::from_slice(&std::fs::read(rejected_path(target)).ok()?).ok()?;
    Some(rejected.version)
}

#[must_use]
pub fn auto_update_allowed(target: &Path) -> bool {
    let Some(installed) = read_installed(target) else {
        return false;
    };
    std::fs::read(target).is_ok_and(|bytes| sha256_hex(&bytes) == installed.sha256)
}

#[derive(Debug, PartialEq, Eq)]
pub enum RunStart {
    Stable,
    Probation(u32),
    RolledBack(String),
}

pub fn begin_run(target: &Path) -> anyhow::Result<RunStart> {
    std::fs::remove_file(bad_path(target)).ok();
    let Some(mut probation) = read_probation(target) else {
        std::fs::remove_file(old_path(target)).ok();
        return Ok(RunStart::Stable);
    };
    probation.starts += 1;
    if probation.starts <= MAX_PROBATION_STARTS || !old_path(target).exists() {
        std::fs::write(
            probation_path(target),
            serde_json::to_vec_pretty(&probation)?,
        )?;
        return Ok(RunStart::Probation(probation.starts));
    }
    roll_back(target, &probation)?;
    Ok(RunStart::RolledBack(probation.version))
}

pub fn roll_back(target: &Path, probation: &Probation) -> anyhow::Result<()> {
    let old = old_path(target);
    let bad = bad_path(target);
    std::fs::remove_file(&bad).ok();
    std::fs::rename(target, &bad).with_context(|| format!("move {} aside", target.display()))?;
    if let Err(e) = std::fs::rename(&old, target) {
        std::fs::rename(&bad, target).ok();
        return Err(e).with_context(|| format!("restore {}", old.display()));
    }
    match &probation.previous {
        Some(previous) => std::fs::write(state_path(target), serde_json::to_vec_pretty(previous)?)?,
        None => std::fs::remove_file(state_path(target)).unwrap_or(()),
    }
    let rejected = Installed {
        version: probation.version.clone(),
        sha256: std::fs::read(&bad)
            .map(|b| sha256_hex(&b))
            .unwrap_or_default(),
    };
    std::fs::write(rejected_path(target), serde_json::to_vec_pretty(&rejected)?)?;
    std::fs::remove_file(probation_path(target)).ok();
    Ok(())
}

pub fn confirm_healthy(target: &Path) {
    if std::fs::remove_file(probation_path(target)).is_ok() {
        std::fs::remove_file(old_path(target)).ok();
    }
}

#[must_use]
pub fn read_installed(target: &Path) -> Option<Installed> {
    serde_json::from_slice(&std::fs::read(state_path(target)).ok()?).ok()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Update,
    Current,
    Ahead,
}

#[must_use]
pub fn decide(newest: Version, installed: Option<&Installed>, on_disk_sha: &str) -> Decision {
    let Some(installed) = installed else {
        return Decision::Update;
    };
    let Some(current) = parse_version(&installed.version) else {
        return Decision::Update;
    };
    if installed.sha256 != on_disk_sha {
        return Decision::Update;
    }
    match newest.cmp(&current) {
        std::cmp::Ordering::Greater => Decision::Update,
        std::cmp::Ordering::Equal => Decision::Current,
        std::cmp::Ordering::Less => Decision::Ahead,
    }
}

#[must_use]
pub fn old_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    target.with_file_name(name)
}

pub fn swap(target: &Path, bytes: &[u8], installed: &Installed) -> anyhow::Result<()> {
    let mut staged_name = target.file_name().unwrap_or_default().to_os_string();
    staged_name.push(".new");
    let staged = target.with_file_name(staged_name);
    std::fs::write(&staged, bytes).with_context(|| staged.display().to_string())?;
    if sha256_hex(&std::fs::read(&staged)?) != installed.sha256 {
        std::fs::remove_file(&staged).ok();
        bail!("staged file does not match the verified checksum");
    }
    let previous = read_installed(target);
    let old = old_path(target);
    std::fs::remove_file(&old).ok();
    if target.exists() {
        std::fs::rename(target, &old)
            .with_context(|| format!("move {} aside", target.display()))?;
    }
    if let Err(e) = std::fs::rename(&staged, target) {
        std::fs::rename(&old, target).ok();
        return Err(e).with_context(|| format!("put the new {}", target.display()));
    }
    std::fs::write(state_path(target), serde_json::to_vec_pretty(installed)?)?;
    if old.exists() {
        let probation = Probation {
            version: installed.version.clone(),
            previous,
            starts: 0,
        };
        std::fs::write(
            probation_path(target),
            serde_json::to_vec_pretty(&probation)?,
        )?;
    }
    Ok(())
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes().filter(|b| !b.is_ascii_whitespace()) {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xff).ok()?);
        }
    }
    Some(out)
}

#[derive(Deserialize)]
struct AttestationList {
    #[serde(default)]
    attestations: Vec<AttestationEntry>,
}

#[derive(Deserialize)]
struct AttestationEntry {
    bundle: Option<Bundle>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bundle {
    dsse_envelope: Envelope,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    payload: String,
    payload_type: String,
}

fn statement_matches(statement: &serde_json::Value, name: &str, sha256: &str) -> bool {
    if statement["predicateType"] != PROVENANCE_PREDICATE {
        return false;
    }
    let subject = statement["subject"].as_array().is_some_and(|subjects| {
        subjects
            .iter()
            .any(|s| s["name"] == name && s["digest"]["sha256"] == sha256)
    });
    let workflow = &statement["predicate"]["buildDefinition"]["externalParameters"]["workflow"];
    subject
        && workflow["repository"] == SOURCE_REPOSITORY
        && workflow["ref"] == RELEASE_REF
        && workflow["path"]
            .as_str()
            .is_some_and(|path| RELEASE_WORKFLOWS.contains(&path))
}

pub fn verify_provenance(api_body: &[u8], name: &str, sha256: &str) -> anyhow::Result<()> {
    let list: AttestationList =
        serde_json::from_slice(api_body).context("attestation list is not JSON")?;
    let found = list
        .attestations
        .iter()
        .filter_map(|a| a.bundle.as_ref())
        .any(|bundle| {
            let envelope = &bundle.dsse_envelope;
            envelope.payload_type == "application/vnd.in-toto+json"
                && base64_decode(&envelope.payload)
                    .and_then(|payload| serde_json::from_slice::<serde_json::Value>(&payload).ok())
                    .is_some_and(|statement| statement_matches(&statement, name, sha256))
        });
    if !found {
        bail!("{name} {sha256} has no provenance from {RELEASE_REF} of {SOURCE_REPOSITORY}");
    }
    Ok(())
}

pub fn check_provenance(name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let sha = sha256_hex(bytes);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(true)
        .build()
        .into();
    let url = format!("{ATTESTATIONS_API}/sha256:{sha}");
    let body = agent
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "bulb-engine-update")
        .call()
        .with_context(|| url.clone())?
        .into_body()
        .with_config()
        .limit(MAX_ARTIFACT_BYTES)
        .read_to_vec()?;
    verify_provenance(&body, name, &sha)
}

pub struct Registry {
    agent: ureq::Agent,
    repository: String,
    token: String,
}

#[derive(Deserialize)]
struct Token {
    token: String,
}

#[derive(Deserialize)]
struct Tags {
    #[serde(default)]
    tags: Vec<String>,
}

const MANIFEST_TYPES: &str = "application/vnd.oci.image.manifest.v1+json";

impl Registry {
    pub fn connect(image: &str) -> anyhow::Result<Self> {
        let repository = image
            .strip_prefix("ghcr.io/")
            .with_context(|| format!("{image} is not a ghcr.io image"))?;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(HTTP_TIMEOUT))
            .http_status_as_error(true)
            .build()
            .into();
        let url = format!("{REGISTRY}/token?scope=repository:{repository}:pull&service=ghcr.io");
        let body = agent
            .get(&url)
            .call()?
            .into_body()
            .with_config()
            .limit(1 << 16)
            .read_to_vec()?;
        let token: Token = serde_json::from_slice(&body)?;
        Ok(Self {
            agent,
            repository: repository.to_owned(),
            token: token.token,
        })
    }

    fn get(&self, path: &str, accept: &str) -> anyhow::Result<Vec<u8>> {
        let url = format!("{REGISTRY}/v2/{}/{path}", self.repository);
        let response = self
            .agent
            .get(&url)
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("Accept", accept)
            .call()
            .with_context(|| url.clone())?;
        Ok(response
            .into_body()
            .with_config()
            .limit(MAX_ARTIFACT_BYTES)
            .read_to_vec()?)
    }

    pub fn tags(&self) -> anyhow::Result<Vec<String>> {
        let tags: Tags =
            serde_json::from_slice(&self.get("tags/list?n=1000", "application/json")?)?;
        Ok(tags.tags)
    }

    pub fn manifest(&self, tag: &str) -> anyhow::Result<Manifest> {
        Ok(serde_json::from_slice(
            &self.get(&format!("manifests/{tag}"), MANIFEST_TYPES)?,
        )?)
    }

    pub fn blob(&self, layer: &Layer) -> anyhow::Result<Vec<u8>> {
        let bytes = self.get(&format!("blobs/{}", layer.digest), "*/*")?;
        verify_blob(&bytes, &layer.digest)?;
        Ok(bytes)
    }
}

pub struct Release {
    pub tag: String,
    pub files: Vec<(String, Vec<u8>)>,
    pub sums: String,
}

pub fn fetch_release(registry: &Registry, tag: &str, files: &[&str]) -> anyhow::Result<Release> {
    let manifest = registry.manifest(tag)?;
    let sums_layer = manifest
        .layer(SUMS_FILE)
        .with_context(|| format!("{tag} has no {SUMS_FILE}"))?;
    let sums = String::from_utf8(registry.blob(sums_layer)?).context("SHA256SUMS is not UTF-8")?;
    let mut out = Vec::new();
    for name in files {
        let layer = manifest
            .layer(name)
            .with_context(|| format!("{tag} has no {name}"))?;
        let bytes = registry.blob(layer)?;
        verify_artifact(&bytes, &sums, name)?;
        check_provenance(name, &bytes)?;
        out.push(((*name).to_owned(), bytes));
    }
    Ok(Release {
        tag: tag.to_owned(),
        files: out,
        sums,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Updated(String),
    Current(String),
    Ahead(String),
    Rejected(String),
    NoRelease,
}

pub fn update_engine(target: &Path) -> anyhow::Result<Outcome> {
    let registry = Registry::connect(ENGINE_IMAGE)?;
    let Some((tag, version)) = newest(&registry.tags()?) else {
        return Ok(Outcome::NoRelease);
    };
    if read_rejected(target).as_deref() == Some(tag.as_str()) {
        return Ok(Outcome::Rejected(tag));
    }
    let on_disk = sha256_hex(&std::fs::read(target).with_context(|| target.display().to_string())?);
    match decide(version, read_installed(target).as_ref(), &on_disk) {
        Decision::Current => return Ok(Outcome::Current(tag)),
        Decision::Ahead => return Ok(Outcome::Ahead(tag)),
        Decision::Update => {}
    }
    let release = fetch_release(&registry, &tag, &[ENGINE_FILE])?;
    let (_, bytes) = &release.files[0];
    let installed = Installed {
        version: release.tag.clone(),
        sha256: sha256_hex(bytes),
    };
    if installed.sha256 == on_disk {
        std::fs::write(state_path(target), serde_json::to_vec_pretty(&installed)?)?;
        return Ok(Outcome::Current(tag));
    }
    swap(target, bytes, &installed)?;
    Ok(Outcome::Updated(tag))
}

pub const LOGON_IMAGE: &str = "ghcr.io/proflyder/windows-logon-provider";
pub const LOGON_FILE: &str = "HomeKompLogon.dll";
pub const LOGON_INSTALLED: &str = r"C:\Program Files\Home\KompLogon\HomeKompLogon.dll";
pub const LOGON_STAGING: &str = r"C:\ProgramData\Home\KompLogon\staged";
pub const STAGED_STATE: &str = "staged.json";

#[derive(Debug, PartialEq, Eq)]
pub enum StageDecision {
    Stage,
    Installed,
    AlreadyStaged,
}

#[must_use]
pub fn decide_stage(
    release_sha: &str,
    installed_sha: Option<&str>,
    staged: Option<&Installed>,
) -> StageDecision {
    if installed_sha == Some(release_sha) {
        return StageDecision::Installed;
    }
    if staged.is_some_and(|s| s.sha256 == release_sha) {
        return StageDecision::AlreadyStaged;
    }
    StageDecision::Stage
}

pub fn write_staged(
    staging: &Path,
    name: &str,
    bytes: &[u8],
    staged: &Installed,
) -> anyhow::Result<()> {
    std::fs::create_dir_all(staging)?;
    let file = staging.join(name);
    let partial = staging.join(format!("{name}.partial"));
    std::fs::write(&partial, bytes)?;
    std::fs::rename(&partial, &file)?;
    std::fs::write(
        staging.join(STAGED_STATE),
        serde_json::to_vec_pretty(staged)?,
    )?;
    Ok(())
}

pub fn stage_logon_provider(installed: &Path, staging: &Path) -> anyhow::Result<Outcome> {
    let registry = Registry::connect(LOGON_IMAGE)?;
    let Some((tag, _)) = newest(&registry.tags()?) else {
        return Ok(Outcome::NoRelease);
    };
    let release = fetch_release(&registry, &tag, &[LOGON_FILE])?;
    let (_, bytes) = &release.files[0];
    let sha = sha256_hex(bytes);
    let installed_sha = std::fs::read(installed).ok().map(|b| sha256_hex(&b));
    let staged: Option<Installed> = std::fs::read(staging.join(STAGED_STATE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    match decide_stage(&sha, installed_sha.as_deref(), staged.as_ref()) {
        StageDecision::Installed => Ok(Outcome::Current(tag)),
        StageDecision::AlreadyStaged => Ok(Outcome::Updated(tag)),
        StageDecision::Stage => {
            write_staged(
                staging,
                LOGON_FILE,
                bytes,
                &Installed {
                    version: tag.clone(),
                    sha256: sha,
                },
            )?;
            Ok(Outcome::Updated(tag))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

#[must_use]
pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Stamp {
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

pub fn restart() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .spawn()
        .context("start the updated engine")?;
    std::process::exit(0);
}

pub fn run_all(logon_provider: bool) -> Vec<(&'static str, anyhow::Result<Outcome>)> {
    let mut results = Vec::new();
    match std::env::current_exe() {
        Ok(target) => results.push(("engine", update_engine(&target))),
        Err(e) => results.push(("engine", Err(e.into()))),
    }
    if logon_provider {
        results.push((
            "logon-provider",
            stage_logon_provider(Path::new(LOGON_INSTALLED), Path::new(LOGON_STAGING)),
        ));
    }
    results
}

pub fn spawn_auto(hours: u32, logon_provider: bool) {
    let Ok(target) = std::env::current_exe() else {
        return;
    };
    match begin_run(&target) {
        Ok(RunStart::RolledBack(version)) => {
            crate::logfile::error(&format!(
                "engine {version} did not stay up; rolled back to the previous binary"
            ));
            if let Err(e) = restart() {
                crate::logfile::error(&format!("restart: {e:#}"));
            }
        }
        Ok(RunStart::Probation(starts)) => {
            crate::logfile::info(&format!("new engine on probation, start {starts}"));
        }
        Ok(RunStart::Stable) => {}
        Err(e) => crate::logfile::error(&format!("probation: {e:#}")),
    }
    let updates = auto_update_allowed(&target);
    if !updates {
        crate::logfile::info("running binary does not match its release record; auto-update off");
    }
    let started = stamp(&target);
    let launched = std::time::Instant::now();
    let every = Duration::from_secs(u64::from(hours.max(1)) * 3600);
    std::thread::spawn(move || {
        let mut next_check = std::time::Instant::now() + Duration::from_secs(120);
        loop {
            std::thread::sleep(Duration::from_secs(60));
            if launched.elapsed() >= HEALTHY_AFTER {
                confirm_healthy(&target);
            }
            if stamp(&target) != started {
                crate::logfile::info("engine binary changed on disk; restarting");
                if let Err(e) = restart() {
                    crate::logfile::error(&format!("restart: {e:#}"));
                }
            }
            if !updates || std::time::Instant::now() < next_check {
                continue;
            }
            next_check = std::time::Instant::now() + every;
            for (what, result) in run_all(logon_provider) {
                match result {
                    Ok(outcome) => crate::logfile::info(&format!("update {what}: {outcome:?}")),
                    Err(e) => crate::logfile::error(&format!("update {what}: {e:#}")),
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn versions_parse_strictly() {
        assert_eq!(parse_version("0.1.42"), Some((0, 1, 42)));
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("sha-0123456789ab"), None);
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version("1.2.x"), None);
        assert_eq!(parse_version("tree-abc"), None);
    }

    #[test]
    fn newest_ignores_non_release_tags() {
        let picked = newest(&tags(&["sha-0123", "0.1.9", "0.1.10", "tree-x", "0.0.99"]));
        assert_eq!(picked, Some(("0.1.10".to_owned(), (0, 1, 10))));
        assert_eq!(newest(&tags(&["latest"])), None);
    }

    #[test]
    fn checksum_lines_in_both_formats() {
        let hash = "a".repeat(64);
        let sums = format!("{hash}  bulb-engine.exe\n{}  *other.dll\n", "B".repeat(64));
        assert_eq!(checksum_for(&sums, "bulb-engine.exe"), Some(hash));
        assert_eq!(checksum_for(&sums, "other.dll"), Some("b".repeat(64)));
        assert_eq!(checksum_for(&sums, "missing"), None);
        assert_eq!(
            checksum_for("short  bulb-engine.exe", "bulb-engine.exe"),
            None
        );
    }

    #[test]
    fn artifact_and_blob_verification() {
        let bytes = b"engine";
        let hash = sha256_hex(bytes);
        let sums = format!("{hash}  bulb-engine.exe\n");
        assert_eq!(
            verify_artifact(bytes, &sums, "bulb-engine.exe").unwrap(),
            hash
        );
        assert!(verify_artifact(b"tampered", &sums, "bulb-engine.exe").is_err());
        assert!(verify_artifact(bytes, &sums, "other").is_err());
        assert!(verify_blob(bytes, &format!("sha256:{hash}")).is_ok());
        assert!(verify_blob(bytes, &format!("sha256:{}", "0".repeat(64))).is_err());
        assert!(verify_blob(bytes, "sha512:abc").is_err());
    }

    #[test]
    fn manifest_layers_by_title() {
        let json = format!(
            r#"{{"layers":[{{"digest":"sha256:{a}","size":1,"annotations":{{"{t}":"bulb-engine.exe"}}}},{{"digest":"sha256:{b}","annotations":{{"{t}":"SHA256SUMS"}}}}]}}"#,
            a = "1".repeat(64),
            b = "2".repeat(64),
            t = TITLE_ANNOTATION
        );
        let manifest: Manifest = serde_json::from_str(&json).unwrap();
        assert!(manifest.layer("SHA256SUMS").unwrap().digest.ends_with('2'));
        assert!(manifest.layer("nope").is_none());
    }

    #[test]
    fn decide_updates_only_forward_from_a_known_install() {
        let installed = Installed {
            version: "0.1.5".to_owned(),
            sha256: "x".to_owned(),
        };
        assert_eq!(decide((0, 1, 6), Some(&installed), "x"), Decision::Update);
        assert_eq!(decide((0, 1, 5), Some(&installed), "x"), Decision::Current);
        assert_eq!(decide((0, 1, 4), Some(&installed), "x"), Decision::Ahead);
        assert_eq!(decide((0, 1, 5), Some(&installed), "y"), Decision::Update);
        assert_eq!(decide((0, 1, 5), None, "x"), Decision::Update);
    }

    #[test]
    fn stage_decision_skips_installed_and_already_staged() {
        let staged = Installed {
            version: "0.2.3".to_owned(),
            sha256: "s".to_owned(),
        };
        assert_eq!(decide_stage("s", Some("s"), None), StageDecision::Installed);
        assert_eq!(
            decide_stage("s", Some("old"), Some(&staged)),
            StageDecision::AlreadyStaged
        );
        assert_eq!(
            decide_stage("n", Some("old"), Some(&staged)),
            StageDecision::Stage
        );
        assert_eq!(decide_stage("n", None, None), StageDecision::Stage);
    }

    #[test]
    fn staged_files_land_with_their_state() {
        let dir = std::env::temp_dir().join(format!("bulb-stage-{}", std::process::id()));
        let staged = Installed {
            version: "0.2.4".to_owned(),
            sha256: sha256_hex(b"dll"),
        };
        write_staged(&dir, LOGON_FILE, b"dll", &staged).unwrap();
        assert_eq!(std::fs::read(dir.join(LOGON_FILE)).unwrap(), b"dll");
        let state: Installed =
            serde_json::from_slice(&std::fs::read(dir.join(STAGED_STATE)).unwrap()).unwrap();
        assert_eq!(state, staged);
        assert!(!dir.join(format!("{LOGON_FILE}.partial")).exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn swap_keeps_the_old_binary_and_records_the_release() {
        let dir = std::env::temp_dir().join(format!("bulb-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("bulb-engine.exe");
        std::fs::write(&target, b"old").unwrap();
        let installed = Installed {
            version: "0.1.7".to_owned(),
            sha256: sha256_hex(b"new"),
        };
        swap(&target, b"new", &installed).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert_eq!(std::fs::read(old_path(&target)).unwrap(), b"old");
        assert_eq!(read_installed(&target), Some(installed));
        let bad = Installed {
            version: "0.1.8".to_owned(),
            sha256: "0".repeat(64),
        };
        assert!(swap(&target, b"newer", &bad).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        confirm_healthy(&target);
        assert!(!old_path(&target).exists());
        assert!(read_probation(&target).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    fn statement(name: &str, sha: &str, git_ref: &str, path: &str) -> String {
        serde_json::json!({
            "predicateType": PROVENANCE_PREDICATE,
            "subject": [{"name": name, "digest": {"sha256": sha}}],
            "predicate": {"buildDefinition": {"externalParameters": {"workflow": {
                "repository": SOURCE_REPOSITORY, "ref": git_ref, "path": path
            }}}}
        })
        .to_string()
    }

    fn base64_encode(bytes: &[u8]) -> String {
        const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
            for i in 0..=chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
            for _ in chunk.len()..3 {
                out.push('=');
            }
        }
        out
    }

    fn api(statements: &[String]) -> Vec<u8> {
        let attestations: Vec<_> = statements
            .iter()
            .map(|s| {
                serde_json::json!({"bundle": {"dsseEnvelope": {
                    "payload": base64_encode(s.as_bytes()),
                    "payloadType": "application/vnd.in-toto+json"
                }}})
            })
            .collect();
        serde_json::to_vec(&serde_json::json!({ "attestations": attestations })).unwrap()
    }

    #[test]
    fn base64_round_trip() {
        for text in ["", "a", "ab", "abc", "abcd", "provenance"] {
            assert_eq!(
                base64_decode(&base64_encode(text.as_bytes())).unwrap(),
                text.as_bytes()
            );
        }
        assert!(base64_decode("ab$c").is_none());
    }

    #[test]
    fn provenance_must_come_from_a_develop_release_workflow() {
        let sha = sha256_hex(b"exe");
        let good = statement(ENGINE_FILE, &sha, RELEASE_REF, RELEASE_WORKFLOWS[0]);
        assert!(verify_provenance(&api(std::slice::from_ref(&good)), ENGINE_FILE, &sha).is_ok());
        let pull = statement(
            ENGINE_FILE,
            &sha,
            "refs/pull/1/merge",
            ".github/workflows/ci.yml",
        );
        assert!(verify_provenance(&api(std::slice::from_ref(&pull)), ENGINE_FILE, &sha).is_err());
        assert!(verify_provenance(&api(&[pull, good]), ENGINE_FILE, &sha).is_ok());
        let other = statement(
            ENGINE_FILE,
            &"0".repeat(64),
            RELEASE_REF,
            RELEASE_WORKFLOWS[1],
        );
        assert!(verify_provenance(&api(&[other]), ENGINE_FILE, &sha).is_err());
        let renamed = statement("other.exe", &sha, RELEASE_REF, RELEASE_WORKFLOWS[1]);
        assert!(verify_provenance(&api(&[renamed]), ENGINE_FILE, &sha).is_err());
        assert!(verify_provenance(b"{\"attestations\": []}", ENGINE_FILE, &sha).is_err());
        assert!(verify_provenance(b"not json", ENGINE_FILE, &sha).is_err());
    }

    fn scratch(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("bulb-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("bulb-engine.exe");
        (dir, target)
    }

    fn record(target: &Path, version: &str, bytes: &[u8]) -> Installed {
        let installed = Installed {
            version: version.to_owned(),
            sha256: sha256_hex(bytes),
        };
        std::fs::write(target, bytes).unwrap();
        std::fs::write(state_path(target), serde_json::to_vec(&installed).unwrap()).unwrap();
        installed
    }

    #[test]
    fn crash_on_start_rolls_back_to_the_old_binary_and_rejects_the_release() {
        let (dir, target) = scratch("rollback");
        let previous = record(&target, "0.1.6", b"good");
        let next = Installed {
            version: "0.1.7".to_owned(),
            sha256: sha256_hex(b"broken"),
        };
        swap(&target, b"broken", &next).unwrap();
        assert_eq!(
            read_probation(&target).unwrap().previous,
            Some(previous.clone())
        );
        for start in 1..=MAX_PROBATION_STARTS {
            assert_eq!(begin_run(&target).unwrap(), RunStart::Probation(start));
        }
        assert_eq!(
            begin_run(&target).unwrap(),
            RunStart::RolledBack("0.1.7".to_owned())
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"good");
        assert_eq!(read_installed(&target), Some(previous));
        assert_eq!(read_rejected(&target).as_deref(), Some("0.1.7"));
        assert!(read_probation(&target).is_none());
        assert_eq!(begin_run(&target).unwrap(), RunStart::Stable);
        assert!(!bad_path(&target).exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn healthy_run_keeps_the_new_binary() {
        let (dir, target) = scratch("healthy");
        record(&target, "0.1.6", b"good");
        let next = Installed {
            version: "0.1.7".to_owned(),
            sha256: sha256_hex(b"fine"),
        };
        swap(&target, b"fine", &next).unwrap();
        assert_eq!(begin_run(&target).unwrap(), RunStart::Probation(1));
        assert!(old_path(&target).exists());
        confirm_healthy(&target);
        assert!(!old_path(&target).exists());
        assert_eq!(begin_run(&target).unwrap(), RunStart::Stable);
        assert_eq!(std::fs::read(&target).unwrap(), b"fine");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn auto_update_needs_a_matching_release_record() {
        let (dir, target) = scratch("devbuild");
        std::fs::write(&target, b"local build").unwrap();
        assert!(!auto_update_allowed(&target));
        record(&target, "0.1.6", b"released");
        assert!(auto_update_allowed(&target));
        std::fs::write(&target, b"local build").unwrap();
        assert!(!auto_update_allowed(&target));
        std::fs::remove_dir_all(&dir).ok();
    }
}
