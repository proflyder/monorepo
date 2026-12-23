use std::fmt;
use std::io;

#[cfg(unix)]
use std::fs::{self, DirBuilder, OpenOptions};
#[cfg(unix)]
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
#[cfg(unix)]
use std::path::{Path, PathBuf};

use subtle::ConstantTimeEq;
use zeroize::{Zeroize, ZeroizeOnDrop};

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct Secret {
    value: String,
}

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
        }
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.value
    }

    fn as_bytes(&self) -> &[u8] {
        self.value.as_bytes()
    }

    #[must_use]
    pub fn ct_eq(&self, candidate: impl AsRef<[u8]>) -> bool {
        self.as_bytes().ct_eq(candidate.as_ref()).into()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret(***)")
    }
}

impl PartialEq for Secret {
    fn eq(&self, other: &Self) -> bool {
        self.ct_eq(other.value.as_bytes())
    }
}

impl Eq for Secret {}

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct Token {
    value: Secret,
}

impl Token {
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: Secret::new(value),
        }
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        self.value.expose()
    }

    #[must_use]
    pub fn ct_eq(&self, candidate: impl AsRef<[u8]>) -> bool {
        self.value.ct_eq(candidate)
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Token(***)")
    }
}

impl PartialEq for Token {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl Eq for Token {}

#[derive(Debug)]
pub enum LoadError {
    Read(io::Error),
    Empty,
}

pub fn load(
    name: &str,
    getenv: &dyn Fn(&str) -> Option<String>,
    read_file: &dyn Fn(&str) -> io::Result<Vec<u8>>,
) -> Result<Option<Token>, LoadError> {
    let trimmed = |raw: &str| {
        let value = raw.trim();
        (!value.is_empty()).then(|| value.to_owned())
    };
    let Some(path) = getenv(&format!("{name}_FILE")).as_deref().and_then(trimmed) else {
        return Ok(getenv(name).as_deref().and_then(trimmed).map(Token::new));
    };
    let content = read_file(&path).map_err(LoadError::Read)?;
    trimmed(&String::from_utf8_lossy(&content))
        .map(|value| Some(Token::new(value)))
        .ok_or(LoadError::Empty)
}

#[cfg(unix)]
pub fn load_or_create<G>(path: &Path, generate: G) -> io::Result<Secret>
where
    G: FnOnce() -> io::Result<Secret>,
{
    load_or_create_with(path, |value| Some(value.to_string()), generate)
}

#[cfg(unix)]
pub fn load_or_create_with<R, G>(path: &Path, normalize: R, generate: G) -> io::Result<Secret>
where
    R: FnOnce(&str) -> Option<String>,
    G: FnOnce() -> io::Result<Secret>,
{
    let stored = match fs::read(path) {
        Ok(raw) => String::from_utf8(raw).ok(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if let Some(value) = stored
        .and_then(|raw| normalize(raw.trim()))
        .filter(|value| !value.is_empty())
    {
        ensure_private_directory(path)?;
        tighten_permissions(path)?;
        return Ok(Secret::new(value));
    }

    let secret = generate()?;
    ensure_private_directory(path)?;
    write_secret(path, &secret)?;
    Ok(secret)
}

#[cfg(unix)]
pub fn load_or_create_hex(path: &Path, bytes: usize) -> io::Result<Token> {
    load_or_create(path, || hex(bytes)).map(|secret| Token::new(secret.expose()))
}

pub fn numeric(digits: usize) -> io::Result<Secret> {
    if digits == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a numeric token needs at least one digit",
        ));
    }
    let mut value = String::with_capacity(digits);
    value.push(char::from(b'0' + uniform_below(9) as u8 + 1));
    for _ in 1..digits {
        value.push(char::from(b'0' + uniform_below(10) as u8));
    }
    Ok(Secret::new(value))
}

pub fn hex(bytes: usize) -> io::Result<Secret> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer)
        .map_err(|error| io::Error::other(format!("getrandom: {error}")))?;
    Ok(Secret::new(hex::encode(buffer)))
}

#[cfg(unix)]
fn write_secret(path: &Path, secret: &Secret) -> io::Result<()> {
    let directory = directory_of(path);
    let mut suffix = [0u8; 8];
    getrandom::fill(&mut suffix)
        .map_err(|error| io::Error::other(format!("getrandom: {error}")))?;
    let temporary = directory.join(format!(".secret-{}.tmp", hex::encode(suffix)));
    let written = write_private(&temporary, secret).and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written?;
    fs::File::open(&directory)?.sync_all()
}

#[cfg(unix)]
fn write_private(path: &Path, secret: &Secret) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(secret.as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_all()
}

#[cfg(unix)]
fn ensure_private_directory(path: &Path) -> io::Result<()> {
    let directory = directory_of(path);
    let mut builder = DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(&directory)?;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
}

#[cfg(unix)]
fn tighten_permissions(path: &Path) -> io::Result<()> {
    let mode = fs::metadata(path)?.permissions().mode() & 0o777;
    if mode != 0o600 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(unix)]
fn directory_of(path: &Path) -> PathBuf {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf()
}

fn uniform_below(bound: u32) -> u32 {
    debug_assert!(bound > 0);
    let zone = u32::MAX - (u32::MAX % bound);
    loop {
        let mut bytes = [0u8; 4];
        getrandom::fill(&mut bytes).expect("getrandom");
        let value = u32::from_le_bytes(bytes);
        if value < zone {
            return value % bound;
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let unique = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("home-secret-{tag}-{}-{unique}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).expect("stat").permissions().mode() & 0o777
    }

    #[test]
    fn debug_and_display_never_show_the_value() {
        let secret = Secret::new("123456");
        assert_eq!(format!("{secret:?}"), "Secret(***)");
        assert!(!format!("{secret:?}").contains("123456"));
        let token = Token::new("0123456789abcdef");
        assert_eq!(format!("{token:?}"), "Token(***)");
    }

    #[test]
    fn comparison_is_constant_time_and_length_safe() {
        let secret = Secret::new("123456");
        assert!(secret.ct_eq("123456"));
        assert!(!secret.ct_eq("1234567"));
        assert!(!secret.ct_eq("123457"));
        assert_eq!(secret, Secret::new("123456"));
        assert_ne!(secret, Secret::new("123457"));
    }

    #[test]
    fn load_or_create_writes_private_file_and_directory() {
        let dir = temp_dir("create");
        let path = dir.join("nested").join("token");
        let secret = load_or_create(&path, || numeric(6)).expect("create");
        assert_eq!(secret.expose().len(), 6);
        assert!(secret.expose().chars().all(|c| c.is_ascii_digit()));
        assert!(!secret.expose().starts_with('0'));
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().expect("parent")), 0o700);
        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            format!("{}\n", secret.expose())
        );

        fs::write(&path, " 654321 \n").expect("write");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod");
        let reused = load_or_create(&path, || numeric(6)).expect("reuse");
        assert_eq!(reused.expose(), "654321");
        assert_eq!(mode(&path), 0o600);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_contents_regenerate() {
        let dir = temp_dir("invalid");
        let path = dir.join("token");
        fs::write(&path, "not digits\n").expect("write");
        let secret = load_or_create_with(
            &path,
            |value| {
                let digits: String = value.chars().filter(char::is_ascii_digit).collect();
                (!digits.is_empty()).then_some(digits)
            },
            || numeric(6),
        )
        .expect("regenerate");
        assert_eq!(secret.expose().len(), 6);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_kept() {
        let dir = temp_dir("unreadable");
        let path = dir.join("token");
        fs::create_dir(&path).expect("a directory cannot be read as a file");
        let mut generated = false;
        load_or_create(&path, || {
            generated = true;
            numeric(6)
        })
        .expect_err("the read error is returned");
        assert!(!generated);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_new_secret_replaces_the_file_as_a_whole() {
        let dir = temp_dir("replace");
        let path = dir.join("token");
        fs::write(&path, "").expect("write");
        let before = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).expect("stat"));
        load_or_create(&path, || numeric(6)).expect("create");
        let after = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).expect("stat"));
        assert_ne!(before, after, "the old file was truncated in place");
        assert_eq!(fs::read_dir(&dir).expect("list").count(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_secret_file_wins_over_the_variable() {
        let env = |file: bool| {
            move |key: &str| match key {
                "TOKEN" => Some("direct".to_owned()),
                "TOKEN_FILE" if file => Some("/run/token".to_owned()),
                _ => None,
            }
        };
        let value = |file, content: &'static [u8]| {
            load("TOKEN", &env(file), &move |_| Ok(content.to_vec()))
                .map(|token| token.map(|token| token.expose().to_owned()))
        };
        assert_eq!(
            value(true, b" file \n").expect("file").as_deref(),
            Some("file")
        );
        assert_eq!(
            value(false, b"").expect("direct").as_deref(),
            Some("direct")
        );
        assert!(matches!(value(true, b" \n"), Err(LoadError::Empty)));
        assert!(matches!(
            load(
                "TOKEN",
                &env(true),
                &|_| Err(io::ErrorKind::NotFound.into())
            ),
            Err(LoadError::Read(_))
        ));
        assert!(
            load("TOKEN", &|_| None, &|_| Ok(Vec::new()))
                .expect("unset")
                .is_none()
        );
    }

    #[test]
    fn numeric_and_hex_shapes() {
        assert_eq!(
            numeric(0).expect_err("zero digits").kind(),
            io::ErrorKind::InvalidInput
        );
        for digits in [1, 6, 12] {
            let value = numeric(digits).expect("numeric");
            assert_eq!(value.expose().len(), digits);
        }
        let token = hex(32).expect("hex");
        assert_eq!(token.expose().len(), 64);
        assert!(token.expose().chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn load_or_create_hex_token() {
        let dir = temp_dir("hex");
        let path = dir.join("control-token");
        let token = load_or_create_hex(&path, 32).expect("create");
        assert_eq!(token.expose().len(), 64);
        assert_eq!(mode(&path), 0o600);
        let again = load_or_create_hex(&path, 32).expect("reuse");
        assert_eq!(token.expose(), again.expose());
        let _ = fs::remove_dir_all(dir);
    }
}
