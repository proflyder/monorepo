#[derive(Clone, Copy, Debug)]
pub struct Usage {
    pub resident_kib: u64,
    pub descriptors: usize,
}

#[cfg(target_os = "linux")]
mod system {
    use super::Usage;

    pub fn of(process: u32) -> Usage {
        let folder = format!("/proc/{process}");
        let status = std::fs::read_to_string(format!("{folder}/status")).expect("status");
        let resident = status
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))
            .and_then(|rest| rest.split_whitespace().next())
            .expect("resident memory");
        let descriptors = std::fs::read_dir(format!("{folder}/fd")).expect("descriptors");
        Usage {
            resident_kib: resident.parse().expect("a number"),
            descriptors: descriptors.count(),
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use std::process::Command;

    use super::Usage;

    fn output(program: &str, arguments: &[&str]) -> String {
        let output = Command::new(program).args(arguments).output();
        String::from_utf8(output.expect(program).stdout).expect("text")
    }

    pub fn of(process: u32) -> Usage {
        let process = process.to_string();
        let resident = output("/bin/ps", &["-o", "rss=", "-p", &process]);
        let files = output("/usr/sbin/lsof", &["-n", "-P", "-F", "f", "-p", &process]);
        let numbered = |line: &&str| {
            let digits = line.strip_prefix('f').unwrap_or_default();
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
        };
        Usage {
            resident_kib: resident.trim().parse().expect("a number"),
            descriptors: files.lines().filter(numbered).count(),
        }
    }
}

#[must_use]
pub fn of(process: u32) -> Usage {
    system::of(process)
}

#[must_use]
pub fn own_descriptors() -> usize {
    std::fs::read_dir("/dev/fd").expect("descriptors").count()
}

#[cfg(target_os = "linux")]
#[must_use]
pub fn memory_holds(process: u32, wanted: &[u8]) -> bool {
    use std::os::unix::fs::FileExt as _;

    let maps = std::fs::read_to_string(format!("/proc/{process}/maps")).expect("maps");
    let memory = std::fs::File::open(format!("/proc/{process}/mem")).expect("memory");
    maps.lines().any(|line| {
        let mut fields = line.split_whitespace();
        let (Some(range), Some(access)) = (fields.next(), fields.next()) else {
            return false;
        };
        let Some((start, end)) = range.split_once('-') else {
            return false;
        };
        let address = |text| u64::from_str_radix(text, 16).expect("address");
        let (start, end) = (address(start), address(end));
        let mut content = vec![0; usize::try_from(end - start).expect("length")];
        access.starts_with("rw")
            && memory.read_exact_at(&mut content, start).is_ok()
            && crate::contains(&content, wanted)
    })
}
