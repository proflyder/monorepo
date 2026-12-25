mod cli;

use clap::Parser as _;

const WORKERS: usize = 2;
const BLOCKING_THREADS: usize = 32;

fn main() -> anyhow::Result<()> {
    let arguments = cli::Arguments::parse();
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKERS)
        .max_blocking_threads(BLOCKING_THREADS)
        .enable_all()
        .build()?
        .block_on(cli::run(arguments))
}
