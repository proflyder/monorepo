use std::io::{BufRead as _, IsTerminal as _, Write as _};

use anyhow::ensure;
use rustix::termios::{LocalModes, OptionalActions, Termios, tcgetattr, tcsetattr};
use thread_backup::keys::PrivateKey;

const OWN_SCREEN: &str = "\x1b[?1049h\x1b[2J\x1b[H";
const BACK: &str = "\x1b[2J\x1b[H\x1b[?1049l";

struct Quiet(Termios);

impl Quiet {
    fn new() -> anyhow::Result<Self> {
        let before = tcgetattr(std::io::stdin())?;
        let mut quiet = before.clone();
        quiet
            .local_modes
            .remove(LocalModes::ECHO | LocalModes::ISIG);
        tcsetattr(std::io::stdin(), OptionalActions::Flush, &quiet)?;
        Ok(Self(before))
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        let _terminal_is_gone = tcsetattr(std::io::stdin(), OptionalActions::Flush, &self.0);
    }
}

pub fn ask_for_private_key() -> anyhow::Result<PrivateKey> {
    let input = std::io::stdin();
    if !input.is_terminal() {
        return PrivateKey::read(input.lock());
    }
    let _quiet = Quiet::new()?;
    eprint!("Paste the private key, it is not shown, then press Enter: ");
    let key = PrivateKey::read(input.lock());
    eprintln!();
    key
}

pub fn show_once(secret: &str) -> anyhow::Result<()> {
    let mut output = std::io::stdout();
    ensure!(
        std::io::stdin().is_terminal() && output.is_terminal(),
        "this shows a private key, so it works only for a person in a terminal"
    );
    let _quiet = Quiet::new()?;
    write!(
        output,
        "{OWN_SCREEN}PRIVATE KEY OF THE COPIES\n\n{secret}\n\n\
         Save it in your password manager now. It is not written to the disk and cannot be shown again.\n\
         Without it no copy can be opened. Whoever has it can read all copies.\n\
         Do not do this in a terminal that records its output or that an agent can read.\n\n\
         Press Enter when it is saved: the screen is cleared."
    )?;
    output.flush()?;
    let answered = std::io::stdin().lock().read_until(b'\n', &mut Vec::new());
    write!(output, "{BACK}")?;
    output.flush()?;
    answered?;
    Ok(())
}
