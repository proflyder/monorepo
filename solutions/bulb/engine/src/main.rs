use anyhow::Context;
use bulb_engine::audio::{AudioSource, Silent, station};
use bulb_engine::config::{self, Config, SourceKind};
use bulb_engine::engine::Engine;
use bulb_engine::fetch::Poller;
use bulb_engine::host::DesktopHost;
use bulb_engine::host::windowed::WindowedHost;
use bulb_engine::hud::data::Snapshot;
use bulb_engine::hud::text::Fonts;
use bulb_engine::snapshot;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "bulb-engine", version, about = "Native Bulb wallpaper engine")]
struct Cli {
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    Run {
        #[arg(long, default_value_t = 1280)]
        width: u32,
        #[arg(long, default_value_t = 720)]
        height: u32,
        #[arg(long)]
        seconds: Option<u64>,
        #[arg(long)]
        silent: bool,
    },
    Snapshot {
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        width: u32,
        #[arg(long)]
        height: u32,
        #[arg(long)]
        no_clock: bool,
        #[arg(long, default_value_t = 1.)]
        scale: f32,
        #[arg(long)]
        offline: bool,
        #[arg(long)]
        hud_json: Option<PathBuf>,
    },
    ConfigPath,
}

fn load(path: Option<PathBuf>) -> anyhow::Result<Config> {
    let path = path
        .or_else(config::default_path)
        .context("no config directory")?;
    Config::load(&path)
}

fn source(config: &Config, silent: bool) -> Box<dyn AudioSource> {
    if silent || config.audio.source == SourceKind::Silent {
        return Box::new(Silent);
    }
    station::target(&config.audio.station, &config.server.url, config.token()).map_or_else(
        || Box::new(Silent) as Box<dyn AudioSource>,
        |t| Box::new(station::StationSource::spawn(t)),
    )
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command.unwrap_or(Command::Run {
        width: 1280,
        height: 720,
        seconds: None,
        silent: false,
    }) {
        Command::ConfigPath => {
            let path = cli
                .config
                .or_else(config::default_path)
                .context("no config directory")?;
            println!("{}", path.display());
            Ok(())
        }
        Command::Snapshot {
            out,
            width,
            height,
            no_clock,
            scale,
            offline,
            hud_json,
        } => {
            let config = load(cli.config)?;
            let shared = snapshot::link(&config, !offline && hud_json.is_none());
            if let Some(path) = hud_json {
                let bytes = std::fs::read(&path).with_context(|| path.display().to_string())?;
                shared.record(Snapshot::parse(&bytes), bulb_engine::fetch::unix_now());
            }
            let opts = snapshot::Options {
                width,
                height,
                scale: scale.clamp(0.5, 4.),
                clock: !no_clock,
                fetch: !offline,
            };
            let rgba = snapshot::render(config, shared, Fonts::system(), &opts)?;
            snapshot::write_png(&out, width, height, &rgba)?;
            println!("{}", out.display());
            Ok(())
        }
        Command::Run {
            width,
            height,
            seconds,
            silent,
        } => {
            let config = load(cli.config)?;
            let poller = Poller::start(&config);
            let src = source(&config, silent);
            let engine = Engine::new(config, src, poller.shared.clone(), Fonts::system());
            let host = Box::new(WindowedHost {
                width,
                height,
                exit_after: seconds.map(Duration::from_secs),
            });
            let result = host.run(engine);
            drop(poller);
            result
        }
    }
}
