use std::io::{BufRead as _, Write as _};

use anyhow::Context;
use windows_owner::console::HiddenInput;

pub trait Dialogue {
    fn agrees(&self, question: &str) -> anyhow::Result<bool>;
    fn invitation(&self) -> anyhow::Result<String>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Window;

fn ask(question: &str) -> std::io::Result<String> {
    print!("{question} ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(answer)
}

impl Dialogue for Window {
    fn agrees(&self, question: &str) -> anyhow::Result<bool> {
        let answer = ask(&format!("{question} [y/N]"))?;
        Ok(answer.trim().eq_ignore_ascii_case("y"))
    }

    fn invitation(&self) -> anyhow::Result<String> {
        println!(
            "Now run `mise run hub:windows-invite` on the workstation. It is valid for 10 minutes."
        );
        let hidden = HiddenInput::begin().context("run this in a PowerShell window")?;
        let answer = ask("Paste the invitation, it stays invisible, and press Enter:")?;
        drop(hidden);
        println!();
        Ok(answer)
    }
}
