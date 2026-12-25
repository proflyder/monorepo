use std::io::Write as _;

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
    print!("type yes if the device shows the same code: ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(answer.trim() == "yes")
}
