use hub_connector::{LoopbackPeer, Owner, OwnerCheck};

use crate::programs::Programs;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub user_sid: String,
    pub image_path: String,
}

pub trait ProcessLookup: Send + Sync + 'static {
    fn process(&self, peer: LoopbackPeer) -> Option<Process>;
}

pub struct ProcessOwnerCheck<L> {
    pub lookup: L,
    pub user_sid: String,
    pub programs: Programs,
}

impl<L: ProcessLookup> OwnerCheck for ProcessOwnerCheck<L> {
    fn owner(&self, peer: LoopbackPeer) -> Owner {
        self.lookup.process(peer).map_or(Owner::Unknown, |process| {
            if process.user_sid == self.user_sid && self.programs.allows(&process.image_path) {
                Owner::AllowedApp
            } else {
                Owner::OtherApp
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(Option<Process>);

    impl ProcessLookup for Fixed {
        fn process(&self, _peer: LoopbackPeer) -> Option<Process> {
            self.0.clone()
        }
    }

    #[test]
    fn user_and_program_must_both_match() {
        let directory = tempfile::tempdir().expect("directory");
        let list = r#"["C:\\Apps\\client.exe"]"#;
        std::fs::write(directory.path().join("programs.json"), list).expect("write");
        let owner = |found: Option<(&str, &str)>| {
            let found = found.map(|(user_sid, image_path)| Process {
                user_sid: user_sid.to_owned(),
                image_path: image_path.to_owned(),
            });
            let check = ProcessOwnerCheck {
                lookup: Fixed(found),
                user_sid: "S-1-5-21-1".to_owned(),
                programs: Programs::new(directory.path()),
            };
            check.owner(LoopbackPeer {
                client: ([127, 0, 0, 1], 50_000).into(),
                listener: ([127, 0, 0, 1], 41_000).into(),
            })
        };
        let allowed = owner(Some(("S-1-5-21-1", r"c:\apps\CLIENT.exe")));
        assert_eq!(allowed, Owner::AllowedApp);
        let second_user = owner(Some(("S-1-5-21-2", r"C:\Apps\client.exe")));
        assert_eq!(second_user, Owner::OtherApp);
        let other_program = owner(Some(("S-1-5-21-1", r"C:\Apps\other.exe")));
        assert_eq!(other_program, Owner::OtherApp);
        assert_eq!(owner(None), Owner::Unknown);
    }
}
