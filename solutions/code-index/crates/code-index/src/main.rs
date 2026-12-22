#![forbid(unsafe_code)]

mod cli;
mod failure;
mod home;
mod indexer;
mod registry;
mod render;
mod search;

#[cfg(test)]
mod tests;

fn main() -> std::process::ExitCode {
    cli::run()
}
