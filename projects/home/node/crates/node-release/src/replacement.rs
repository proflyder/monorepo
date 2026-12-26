use anyhow::{Context, ensure};

use crate::version::Version;

pub trait Node {
    fn stop(&self) -> anyhow::Result<()>;

    fn start(&self) -> anyhow::Result<()>;

    fn back_up(&self, current: Version) -> anyhow::Result<()>;

    fn move_to(&self, wanted: Version, current: Version) -> anyhow::Result<()>;

    fn return_to(&self, current: Version) -> anyhow::Result<()>;

    fn remove(&self, version: Version) -> anyhow::Result<()>;

    fn prune(&self, current: Version, previous: Version) -> anyhow::Result<()>;
}

pub fn replace(
    node: &dyn Node,
    current: Version,
    wanted: Version,
    drill: bool,
) -> anyhow::Result<()> {
    if let Err(error) = node.stop().and_then(|()| node.back_up(current)) {
        node.start()
            .context("the update did not begin and the old version did not start")?;
        node.remove(wanted)?;
        return Err(error.context("the update did not begin"));
    }
    let tried = node.move_to(wanted, current).and_then(|()| {
        ensure!(!drill, "drill: a failure was requested");
        Ok(())
    });
    if let Err(error) = tried {
        node.return_to(current).with_context(|| {
            format!("the update failed ({error:#}) and version {current} did not come back")
        })?;
        node.remove(wanted)?;
        return Err(error.context(format!("version {current} is back")));
    }
    node.prune(wanted, current)
}
