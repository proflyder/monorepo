use std::path::PathBuf;

pub fn dir() -> PathBuf {
    solution_dir("testdata")
}

pub fn crate_dir() -> PathBuf {
    solution_dir("crates/currency-bot")
}

fn solution_dir(name: &str) -> PathBuf {
    let Ok(root) = std::env::var("TEST_SRCDIR") else {
        return PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(name);
    };
    let workspace = std::env::var("TEST_WORKSPACE").unwrap_or_default();
    let relative = PathBuf::from("solutions/currency-bot").join(name);
    let with_workspace = PathBuf::from(&root).join(&workspace).join(&relative);
    if with_workspace.is_dir() {
        return with_workspace;
    }
    PathBuf::from(root).join(relative)
}
