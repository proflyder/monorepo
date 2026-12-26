use std::io::{BufRead, Write};

use anyhow::{anyhow, bail};
use hub_guard::control::{Command, ControlClient, EnrolmentStep, Reply};
use qrcode::QrCode;
use qrcode::render::unicode::Dense1x2;

pub async fn run(mut guard: ControlClient, command: Command) -> anyhow::Result<()> {
    let mut reply = guard.call(&command).await?;
    loop {
        let Reply::Enrolment(step) = reply else {
            bail!("the guard gave an unexpected answer");
        };
        match step {
            EnrolmentStep::Invite { text, valid_s } => {
                let code = QrCode::new(&text).map_err(|error| anyhow!("{error}"))?;
                println!("{}", code.render::<Dense1x2>().build());
                println!("{text}");
                println!("valid for {valid_s} s and for one device");
            }
            EnrolmentStep::Candidate {
                client,
                code,
                attested,
            } => {
                println!("device {client}");
                if !attested {
                    println!("WARNING: the device gave no proof that its keys are in hardware");
                }
                println!("code {} {}", &code[..4], &code[4..]);
                if !confirmed()? {
                    bail!("not confirmed");
                }
                guard.send(&Command::Confirm).await?;
            }
            EnrolmentStep::Finished { client } => {
                println!("stored {client}");
                return Ok(());
            }
        }
        reply = guard.receive().await?;
    }
}

fn confirmed() -> std::io::Result<bool> {
    ask(std::io::stdin().lock(), std::io::stdout())
}

fn ask(mut input: impl BufRead, mut output: impl Write) -> std::io::Result<bool> {
    loop {
        write!(
            output,
            "Does the device show the same code? Type the word yes or no: "
        )?;
        output.flush()?;
        let mut answer = String::new();
        input.read_line(&mut answer)?;
        match answer.trim().to_lowercase().as_str() {
            "yes" | "y" => return Ok(true),
            "" | "no" | "n" => return Ok(false),
            _ => writeln!(output, "Please answer yes or no, not the code.")?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answered(typed: &str) -> (bool, usize) {
        let mut shown = Vec::new();
        let confirmed = ask(typed.as_bytes(), &mut shown).expect("an answer");
        let shown = String::from_utf8(shown).expect("text");
        (confirmed, shown.matches("Type the word yes or no").count())
    }

    #[test]
    fn yes_is_accepted_in_any_case_and_with_any_line_end() {
        for typed in ["yes\n", "y\n", "YES\r\n", " Y \n", "Yes"] {
            assert_eq!(answered(typed), (true, 1), "{typed:?}");
        }
    }

    #[test]
    fn no_an_empty_answer_and_a_closed_input_refuse() {
        for typed in ["no\n", "N\n", "\n", "\r\n", ""] {
            assert_eq!(answered(typed), (false, 1), "{typed:?}");
        }
    }

    #[test]
    fn another_answer_asks_again() {
        assert_eq!(answered("5504 7026\nyep\nyes\n"), (true, 3));
        assert_eq!(answered("55047026\n"), (false, 2));
    }
}
