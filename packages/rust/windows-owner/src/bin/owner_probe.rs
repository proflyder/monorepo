#[cfg(windows)]
mod probe {
    use std::io::{self, Write as _};
    use std::path::Path;
    use std::process::{Command, ExitCode, Stdio};
    use std::time::Duration;

    use windows_owner::console;
    use windows_owner::job::{Breakaway, Job, this_process_ends_with_its_job};
    use windows_owner::launch::{LaunchError, outside_of_the_terminal};

    const LIFETIME: Duration = Duration::from_secs(120);
    const INTERRUPTED: u8 = 7;
    const HIDDEN: u8 = 8;

    pub fn run() -> io::Result<ExitCode> {
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        match arguments[..] {
            ["wait"] => wait("ready"),
            ["interruptible"] => return interruptible(),
            ["interrupt", process] => {
                let process = process.parse().map_err(io::Error::other)?;
                console::leave_own_and_interrupt(process)?;
            }
            ["hide"] => return hide(),
            ["family"] => {
                let child = Command::new(std::env::current_exe()?)
                    .arg("wait")
                    .stdout(Stdio::null())
                    .spawn()?;
                wait(&child.id().to_string());
            }
            ["supervisor"] => supervisor()?,
            ["launch", report] => launch(report)?,
            ["report", report] => {
                let text = this_process_ends_with_its_job()?.to_string();
                let unfinished = Path::new(report).with_extension("part");
                std::fs::write(&unfinished, format!("{} {text}", std::process::id()))?;
                std::fs::rename(unfinished, report)?;
                std::thread::sleep(LIFETIME);
            }
            _ => return Ok(ExitCode::from(2)),
        }
        Ok(ExitCode::SUCCESS)
    }

    fn hide() -> io::Result<ExitCode> {
        let before = console::shows_input()?;
        let hidden = console::HiddenInput::begin()?;
        let during = console::shows_input()?;
        drop(hidden);
        let restored = before && !during && console::shows_input()?;
        Ok(ExitCode::from(if restored { HIDDEN } else { 1 }))
    }

    fn say(text: &str) {
        println!("{text}");
        let _ = io::stdout().flush();
    }

    fn wait(text: &str) {
        say(text);
        std::thread::sleep(LIFETIME);
    }

    fn runtime() -> io::Result<tokio::runtime::Runtime> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
    }

    fn interruptible() -> io::Result<ExitCode> {
        runtime()?.block_on(async {
            let mut interrupted = tokio::signal::windows::ctrl_c()?;
            say("ready");
            interrupted.recv().await;
            Ok(ExitCode::from(INTERRUPTED))
        })
    }

    fn supervisor() -> io::Result<()> {
        let all = Job::ending_with_its_handle(Breakaway::Refused)?;
        all.hold_this_process()?;
        let part = Job::ending_with_its_handle(Breakaway::Refused)?;
        let mut command = Command::new(std::env::current_exe()?);
        let child = part.spawn(command.arg("family").stdout(Stdio::inherit()))?;
        wait(&child.id().to_string());
        Ok(())
    }

    fn launch(report: &str) -> io::Result<()> {
        let mut command = Command::new(std::env::current_exe()?);
        command
            .args(["report", report])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match outside_of_the_terminal(&mut command) {
            Ok(_) => say("launched"),
            Err(LaunchError::KeptByTerminal) => say("kept"),
            Err(LaunchError::Failed(error)) => return Err(error),
        }
        Ok(())
    }
}

#[cfg(windows)]
fn main() -> std::io::Result<std::process::ExitCode> {
    probe::run()
}

#[cfg(not(windows))]
fn main() {}
