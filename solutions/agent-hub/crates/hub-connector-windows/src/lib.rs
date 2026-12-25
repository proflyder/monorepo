use hub_connector::{LoopbackPeer, Owner, OwnerCheck};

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
    pub allowed: Process,
}

impl<L: ProcessLookup> OwnerCheck for ProcessOwnerCheck<L> {
    fn owner(&self, peer: LoopbackPeer) -> Owner {
        self.lookup.process(peer).map_or(Owner::Unknown, |process| {
            let same_image = process
                .image_path
                .eq_ignore_ascii_case(&self.allowed.image_path);
            if process.user_sid == self.allowed.user_sid && same_image {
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

    fn process(user_sid: &str, image_path: &str) -> Process {
        Process {
            user_sid: user_sid.to_owned(),
            image_path: image_path.to_owned(),
        }
    }

    fn owner(found: Option<Process>) -> Owner {
        let check = ProcessOwnerCheck {
            lookup: Fixed(found),
            allowed: process("S-1-5-21-1", r"C:\Apps\client.exe"),
        };
        check.owner(LoopbackPeer {
            client: ([127, 0, 0, 1], 50_000).into(),
            listener: ([127, 0, 0, 1], 41_000).into(),
        })
    }

    #[test]
    fn user_and_program_must_both_match() {
        let found = |sid, path| owner(Some(process(sid, path)));
        assert_eq!(
            found("S-1-5-21-1", r"c:\apps\CLIENT.exe"),
            Owner::AllowedApp
        );
        assert_eq!(found("S-1-5-21-2", r"C:\Apps\client.exe"), Owner::OtherApp);
        assert_eq!(found("S-1-5-21-1", r"C:\Apps\other.exe"), Owner::OtherApp);
        assert_eq!(owner(None), Owner::Unknown);
    }
}
