#![forbid(unsafe_code)]

mod answer;
mod cli;
mod context;
mod failure;
mod home;
mod indexer;
mod pages;
mod registry;
mod related;
mod render;
mod search;
mod show;

#[cfg(test)]
mod tests;

fn main() -> std::process::ExitCode {
    cli::run()
}
