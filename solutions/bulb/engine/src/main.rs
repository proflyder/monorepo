#![cfg_attr(windows, windows_subsystem = "windows")]

use anyhow::Context;
use bulb_engine::audio::permission::Ask;
use bulb_engine::audio::select::Auto;
use bulb_engine::audio::{AudioSource, Silent, station};
use bulb_engine::config::{self, Config, SourceKind};
use bulb_engine::engine::Engine;
use bulb_engine::fetch::Poller;
use bulb_engine::host::DesktopHost;
use bulb_engine::host::wallpaper::WallpaperHost;
use bulb_engine::host::windowed::WindowedHost;
use bulb_engine::hud::data::Snapshot;
use bulb_engine::hud::text::Fonts;
use bulb_engine::lockscreen::{self, Schedule};
use bulb_engine::{install, logfile, platform, snapshot, update};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::time::Duration;

#[global_allocator]
static ALLOCATOR: bulb_engine::alloc::Allocator = bulb_engine::alloc::Allocator;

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
        #[arg(long)]
        wallpaper: bool,
        #[arg(long, hide = true)]
        supervised: bool,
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
    Lockscreen {
        #[arg(long)]
        once: bool,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    LockscreenSetup {
        #[arg(long)]
        remove: bool,
    },
    Install {
        #[arg(long)]
        no_lockscreen: bool,
    },
    Uninstall,
    ConfigPath,
    Update,
    VerifyRelease {
        file: PathBuf,
        #[arg(long)]
        name: String,
    },
    RequestPermissions,
}

fn config_path(path: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    path.or_else(config::default_path)
        .context("no config directory")
}

fn load(path: Option<PathBuf>) -> anyhow::Result<Config> {
    bulb_engine::registry().load(&config_path(path)?)
}

#[cfg(any(windows, target_os = "macos", test))]
fn lock_task(path: &std::path::Path, no_lockscreen: bool) -> anyhow::Result<(u32, bool)> {
    let config = bulb_engine::registry().load(path)?;
    Ok((
        config.lockscreen.minutes,
        config.lockscreen.enabled && !no_lockscreen,
    ))
}

fn station_source(config: &Config) -> Box<dyn AudioSource> {
    station::target(&config.audio.station, &config.server.url, config.token()).map_or_else(
        || Box::new(Silent) as Box<dyn AudioSource>,
        |t| Box::new(station::StationSource::spawn(t)),
    )
}

fn source(config: &Config, silent: bool, ask: Ask) -> Box<dyn AudioSource> {
    if silent {
        return Box::new(Silent);
    }
    let system = || {
        platform::system_audio(ask)
            .inspect_err(|e| logfile::error(e))
            .ok()
    };
    match config.audio.source {
        SourceKind::Silent => Box::new(Silent),
        SourceKind::Station => station_source(config),
        SourceKind::System => system().unwrap_or_else(|| station_source(config)),
        SourceKind::Auto => system().map_or_else(
            || station_source(config),
            |sys| Box::new(Auto::new(sys, station_source(config))),
        ),
    }
}

fn render_lock(config: &Config) -> anyhow::Result<Vec<u8>> {
    let (width, height) = platform::primary_resolution().unwrap_or((1920, 1080));
    let shared = snapshot::link(config, true);
    let opts = snapshot::Options {
        width,
        height,
        scale: 1.,
        clock: false,
        fetch: true,
    };
    let rgba = snapshot::render(
        config.clone(),
        bulb_engine::registry(),
        shared,
        Fonts::system(),
        &opts,
    )?;
    lockscreen::encode_png(width, height, &rgba)
}

fn lock_once(config: &Config, out: Option<PathBuf>) -> anyhow::Result<()> {
    let target = match out {
        Some(p) => platform::LockTarget::File(p),
        None => platform::lock_target(config.lockscreen.path.as_deref())
            .context("no place for the lock screen image")?,
    };
    let touches_lock_screen = !matches!(target, platform::LockTarget::File(_));
    if lockscreen::skip_refresh(touches_lock_screen, platform::session_locked()) {
        logfile::say(lockscreen::SKIPPED_LOCKED);
        return Ok(());
    }
    let png = render_lock(config)?;
    let image = match &target {
        platform::LockTarget::File(p) => {
            lockscreen::atomic_write(p, &png)?;
            p.clone()
        }
        platform::LockTarget::Machine(p) | platform::LockTarget::User(p) => {
            let dir = p.parent().context("lock screen image has no folder")?;
            std::fs::create_dir_all(dir)?;
            lockscreen::write_snapshot(dir, bulb_engine::fetch::unix_now() as u64, &png)?
        }
    };
    if let Err(e) = platform::apply_lock(&target, &image) {
        std::fs::remove_file(&image).ok();
        return Err(e);
    }
    if touches_lock_screen && let Some(dir) = image.parent() {
        lockscreen::prune_snapshots(dir, &image, lockscreen::KEEP_SNAPSHOTS)?;
    }
    logfile::say(&image.display().to_string());
    Ok(())
}

fn main() -> std::process::ExitCode {
    platform::dpi_aware();
    let cli = match Cli::try_parse_from(install::launch_arguments(std::env::args_os())) {
        Ok(cli) => cli,
        Err(e) => {
            platform::attach_console();
            e.print().ok();
            return std::process::ExitCode::from(u8::try_from(e.exit_code()).unwrap_or(2));
        }
    };
    #[cfg(target_os = "macos")]
    if cli.command.is_none() {
        logfile::init(logfile::default_path());
        return match install::platform::launched_without_arguments() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                logfile::error(&format!("{e:#}"));
                std::process::ExitCode::FAILURE
            }
        };
    }
    let command = cli.command.unwrap_or(Command::Run {
        width: 1280,
        height: 720,
        seconds: None,
        silent: false,
        wallpaper: false,
        supervised: false,
    });
    if !matches!(
        command,
        Command::Run {
            wallpaper: true,
            ..
        }
    ) {
        platform::attach_console();
    }
    let developer_run = matches!(
        command,
        Command::Snapshot { .. }
            | Command::Run {
                wallpaper: false,
                ..
            }
    );
    logfile::init(if developer_run {
        logfile::dev_path()
    } else {
        logfile::default_path()
    });
    logfile::info(&format!(
        "start {} {}",
        env!("CARGO_PKG_VERSION"),
        std::env::args().skip(1).collect::<Vec<_>>().join(" ")
    ));
    match dispatch(cli.config, command) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            logfile::error(&format!("{e:#}"));
            std::process::ExitCode::FAILURE
        }
    }
}

fn dispatch(config_arg: Option<PathBuf>, command: Command) -> anyhow::Result<()> {
    match command {
        Command::ConfigPath => {
            println!("{}", config_path(config_arg)?.display());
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
            let config = load(config_arg)?;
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
            let rgba = snapshot::render(
                config,
                bulb_engine::registry(),
                shared,
                Fonts::system(),
                &opts,
            )?;
            snapshot::write_png(&out, width, height, &rgba)?;
            logfile::say(&out.display().to_string());
            Ok(())
        }
        Command::Lockscreen { once, out } => {
            let config = load(config_arg)?;
            if once {
                return lock_once(&config, out);
            }
            let mut schedule = Schedule::new(config.lockscreen.minutes);
            loop {
                let now = bulb_engine::fetch::unix_now() as u64;
                if schedule.due(now) {
                    if let Err(e) = lock_once(&config, out.clone()) {
                        logfile::error(&format!("lock screen: {e:#}"));
                    }
                    schedule.done(now);
                }
                std::thread::sleep(schedule.wait(now).max(Duration::from_secs(1)));
            }
        }
        Command::RequestPermissions => platform::request_permissions(),
        Command::LockscreenSetup { remove } => platform::lock_setup(remove),
        Command::VerifyRelease { file, name } => {
            let bytes = std::fs::read(&file).with_context(|| file.display().to_string())?;
            update::check_provenance(&name, &bytes)?;
            logfile::say(&format!(
                "{name} {} has signed provenance",
                update::sha256_hex(&bytes)
            ));
            Ok(())
        }
        Command::Update => {
            let config = load(config_arg)?;
            let mut failed = false;
            for (what, result) in update::run_all(config.update.logon_provider) {
                match result {
                    Ok(outcome) => logfile::say(&format!("{what}: {outcome:?}")),
                    Err(e) => {
                        failed = true;
                        logfile::error(&format!("{what}: {e:#}"));
                    }
                }
            }
            if failed {
                anyhow::bail!("update failed");
            }
            Ok(())
        }
        #[cfg(any(windows, target_os = "macos"))]
        Command::Install { no_lockscreen } => {
            let path = config_path(config_arg)?;
            let (minutes, lock_screen) = lock_task(&path, no_lockscreen)?;
            install::platform::install(&path, minutes, lock_screen)
        }
        #[cfg(any(windows, target_os = "macos"))]
        Command::Uninstall => install::platform::uninstall(),
        #[cfg(not(any(windows, target_os = "macos")))]
        Command::Install { .. } | Command::Uninstall => {
            let _ = install::AGENT_LABEL;
            anyhow::bail!("install needs Windows or macOS")
        }
        Command::Run {
            width,
            height,
            seconds,
            silent,
            wallpaper,
            supervised,
        } => {
            let config = load(config_arg)?;
            platform::report_memory();
            if wallpaper && cfg!(windows) && config.update.enabled {
                update::spawn_auto(
                    config.update.hours,
                    config.update.logon_provider,
                    update::Restart::new(supervised),
                );
            }
            let poller = Poller::start(&config);
            let ask = if wallpaper {
                Ask::OncePerBinary
            } else {
                Ask::Never
            };
            let src = source(&config, silent, ask);
            let media = config
                .media
                .enabled
                .then(|| platform::now_playing(&config.server.url, config.token()))
                .flatten();
            let chores = if wallpaper {
                platform::wallpaper_chores(&config, &bulb_engine::registry(), poller.shared.clone())
            } else {
                Vec::new()
            };
            let mut engine = Engine::new(
                config,
                bulb_engine::registry(),
                src,
                poller.shared.clone(),
                Fonts::system(),
            );
            if let Some(m) = media {
                engine.set_media(m);
            }
            let exit_after = seconds.map(Duration::from_secs);
            let host: Box<dyn DesktopHost> = if wallpaper {
                Box::new(WallpaperHost {
                    desktop: platform::desktop()?,
                    exit_after,
                    chores,
                })
            } else {
                Box::new(WindowedHost {
                    width,
                    height,
                    exit_after,
                })
            };
            let result = host.run(engine);
            drop(poller);
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_refuses_a_broken_config_and_accepts_a_missing_one() {
        let path = std::env::temp_dir().join(format!("bulb-install-{}.toml", std::process::id()));
        std::fs::remove_file(&path).ok();
        let defaults = Config::default().lockscreen;
        assert_eq!(
            lock_task(&path, false).unwrap(),
            (defaults.minutes, defaults.enabled)
        );
        assert!(!lock_task(&path, true).unwrap().1);
        std::fs::write(&path, "[lockscreen]\nminuts = 5\n").unwrap();
        let broken = lock_task(&path, false);
        std::fs::remove_file(&path).ok();
        assert!(broken.is_err());
    }

    #[test]
    fn the_scheduled_command_line_runs_a_supervised_wallpaper() {
        let line = install::wallpaper_arguments(std::path::Path::new("engine.toml"));
        let args = line.split(' ').map(|a| a.trim_matches('"'));
        let cli = Cli::try_parse_from(std::iter::once("bulb-engine").chain(args)).unwrap();
        assert_eq!(cli.config, Some(PathBuf::from("engine.toml")));
        assert!(matches!(
            cli.command,
            Some(Command::Run {
                wallpaper: true,
                supervised: true,
                ..
            })
        ));
    }
}
