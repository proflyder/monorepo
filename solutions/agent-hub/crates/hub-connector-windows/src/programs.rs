use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const FILE: &str = "programs.json";
const NEW_FILE: &str = "programs.json.new";
const MAX_PROGRAMS: usize = 16;
const VERBATIM: &str = r"\\?\";

#[derive(Debug, thiserror::Error)]
pub enum ProgramError {
    #[error("the list of programs cannot be read or written: {0}")]
    Io(#[from] io::Error),
    #[error("the list of programs is damaged")]
    Format,
    #[error("the program is not an .exe file on a local drive")]
    Path,
    #[error("the list of programs is full")]
    Full,
}

#[derive(Clone, Debug)]
pub struct Programs {
    directory: PathBuf,
}

impl Programs {
    #[must_use]
    pub fn new(directory: &Path) -> Self {
        Self {
            directory: directory.to_owned(),
        }
    }

    pub fn load(&self) -> Result<Vec<String>, ProgramError> {
        match fs::read(self.directory.join(FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| ProgramError::Format),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error.into()),
        }
    }

    #[must_use]
    pub fn allows(&self, image_path: &str) -> bool {
        self.load().is_ok_and(|programs| {
            programs
                .iter()
                .any(|program| program.eq_ignore_ascii_case(image_path))
        })
    }

    pub fn allow(&self, program: &Path) -> Result<String, ProgramError> {
        let resolved = fs::canonicalize(program)?;
        let path = local_path(resolved.to_str().ok_or(ProgramError::Path)?)?;
        let mut programs = self.load()?;
        if programs
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&path))
        {
            return Ok(path);
        }
        if programs.len() >= MAX_PROGRAMS {
            return Err(ProgramError::Full);
        }
        programs.push(path.clone());
        self.save(&programs)?;
        Ok(path)
    }

    pub fn disallow(&self, path: &str) -> Result<bool, ProgramError> {
        let mut programs = self.load()?;
        let before = programs.len();
        programs.retain(|known| !known.eq_ignore_ascii_case(path));
        self.save(&programs)?;
        Ok(programs.len() < before)
    }

    fn save(&self, programs: &[String]) -> Result<(), ProgramError> {
        let new = self.directory.join(NEW_FILE);
        fs::write(&new, serde_json::to_vec_pretty(programs).expect("text"))?;
        Ok(fs::rename(new, self.directory.join(FILE))?)
    }
}

fn local_path(resolved: &str) -> Result<String, ProgramError> {
    let path = resolved.strip_prefix(VERBATIM).unwrap_or(resolved);
    let on_a_drive =
        matches!(path.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic());
    let is_program = path.to_ascii_lowercase().ends_with(".exe");
    if on_a_drive && is_program {
        Ok(path.to_owned())
    } else {
        Err(ProgramError::Path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_programs_on_a_drive_can_be_allowed() {
        assert_eq!(
            local_path(r"\\?\C:\Apps\client.exe").expect("path"),
            r"C:\Apps\client.exe"
        );
        for path in [
            r"\\?\UNC\server\share\client.exe",
            r"\\server\share\client.exe",
            r"C:\Apps\client.cmd",
            r"client.exe",
            "",
        ] {
            assert!(local_path(path).is_err(), "{path}");
        }
    }

    #[test]
    fn a_missing_or_damaged_list_allows_nothing() {
        let directory = tempfile::tempdir().expect("directory");
        let programs = Programs::new(directory.path());
        assert!(!programs.allows(r"C:\Apps\client.exe"));
        programs
            .save(&[r"C:\Apps\client.exe".to_owned()])
            .expect("save");
        assert!(programs.allows(r"c:\apps\CLIENT.exe"));
        assert!(!programs.allows(r"C:\Apps\client.exe.exe"));
        fs::write(directory.path().join(FILE), "[").expect("write");
        assert!(!programs.allows(r"C:\Apps\client.exe"));
        assert!(programs.disallow(r"C:\Apps\client.exe").is_err());
    }

    #[test]
    fn a_program_is_removed_without_regard_to_case() {
        let directory = tempfile::tempdir().expect("directory");
        let programs = Programs::new(directory.path());
        programs
            .save(&[r"C:\Apps\client.exe".to_owned()])
            .expect("save");
        assert!(programs.disallow(r"C:\APPS\client.exe").expect("removed"));
        assert!(!programs.disallow(r"C:\APPS\client.exe").expect("unknown"));
        assert!(programs.load().expect("list").is_empty());
    }
}
