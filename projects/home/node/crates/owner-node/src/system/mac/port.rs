use anyhow::ensure;
use node_release::system::System;

const LSOF: &str = "/usr/sbin/lsof";

pub fn only_listener(system: &dyn System, port: u16, family: &[u32]) -> anyhow::Result<()> {
    let wanted = format!("-iTCP:{port}");
    let text = system.run(LSOF, &["-nP", "-a", &wanted, "-sTCP:LISTEN", "-Fpn"])?;
    check(&text, family, &format!("127.0.0.1:{port}"))
}

fn check(text: &str, family: &[u32], origin: &str) -> anyhow::Result<()> {
    let mut processes = 0;
    for line in text.lines() {
        let ours = match line.split_at_checked(1) {
            Some(("p", process)) => {
                processes += 1;
                process
                    .parse()
                    .is_ok_and(|process| family.contains(&process))
            }
            Some(("n", address)) => address == origin,
            _ => true,
        };
        ensure!(
            ours,
            "the port belongs to another process or is open to the network"
        );
    }
    ensure!(processes == 1, "{processes} processes listen");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_foreign_or_open_listener_is_found() {
        let origin = "127.0.0.1:3783";
        assert!(check("p70\nf20\nn127.0.0.1:3783\n", &[69, 70], origin).is_ok());
        for text in [
            "p71\nf20\nn127.0.0.1:3783\n",
            "p70\nf20\nn*:3783\n",
            "p70\nf20\nn127.0.0.1:3783\np71\nf3\nn*:3783\n",
            "",
        ] {
            assert!(check(text, &[70], origin).is_err(), "{text}");
        }
    }
}
