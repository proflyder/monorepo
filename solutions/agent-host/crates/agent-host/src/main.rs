use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use agent_host::{Event, InstanceConfig, SessionHandle, SessionId, SessionSpec, TurnInput};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "agent-host",
    version,
    about = "Assistant host over an unmodified CLI agent"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Serve {
        #[arg(long)]
        config: PathBuf,
    },
    Check {
        #[arg(long)]
        config: PathBuf,
    },
    Login {
        #[arg(long)]
        config: PathBuf,
    },
    Cli {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        channel: Option<String>,
        #[arg(long)]
        term: Option<String>,
    },
    Smoke {
        #[arg(long)]
        url: String,
        #[arg(long)]
        key_env: String,
        #[arg(long, default_value = agent_host::smoke::SMOKE_TEXT)]
        text: String,
        #[arg(long, default_value_t = 150)]
        timeout_s: u64,
        #[arg(long, default_value_t = 240)]
        retry_window_s: u64,
    },
    HubEnrol {
        #[arg(long)]
        config: PathBuf,
    },
    Compact {
        #[arg(long)]
        config: PathBuf,
        #[arg(long, required = true)]
        all: bool,
        #[arg(long)]
        dry_run: bool,
    },
    Turn {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        channel: String,
        #[arg(long)]
        conversation: String,
        #[arg(long, default_value_t = 0)]
        generation: u32,
        #[arg(long)]
        resume: bool,
        #[arg(long, default_value_t = 1)]
        repeat: u32,
        #[arg(long)]
        json: bool,
        prompt: Vec<String>,
    },
}

fn main() -> ExitCode {
    home_tls::install_crypto_provider();
    if agent_host::workspace::askpass_requested() {
        println!("{}", agent_host::workspace::askpass_reply());
        return ExitCode::SUCCESS;
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_or(ExitCode::FAILURE, |runtime| runtime.block_on(start()))
}

async fn start() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("agent-host: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    match cli.command {
        Command::Serve { config } => {
            let config = InstanceConfig::load(&config)?;
            restrict_file_mode();
            agent_host::serve(config, shutdown_signal()).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Cli {
            config,
            channel,
            term,
        } => {
            let config = agent_host::interactive_config(InstanceConfig::load(&config)?)?;
            restrict_file_mode();
            let proxy = agent_host::egress::ensure(&config).await?;
            let mut command =
                agent_host::cli::command(&config, channel.as_deref(), term.as_deref()).await?;
            let status = command.status().await?;
            if let Some(proxy) = proxy {
                proxy.cancel();
            }
            Ok(if status.success() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        Command::Login { config } => {
            let config = agent_host::interactive_config(InstanceConfig::load(&config)?)?;
            restrict_file_mode();
            let proxy = agent_host::egress::ensure(&config).await?;
            let mut command = agent_host::login::command(&config)?;
            let status = command.status().await?;
            if let Some(proxy) = proxy {
                proxy.cancel();
            }
            let state = agent_host::login::LoginState::new(&config).status();
            println!("{}", serde_json::json!({ "login": state }));
            Ok(
                if status.success() && state == agent_host::login::LoginStatus::Ok {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                },
            )
        }
        Command::HubEnrol { config } => {
            let agents = InstanceConfig::load(&config)?.agents;
            let state_dir = agents
                .hub_state_dir
                .ok_or_else(|| anyhow::anyhow!("agents.hub_state_dir is not set"))?;
            restrict_file_mode();
            let state = agent_work_hub::HubState::open(&state_dir, agents.relay.as_deref())?;
            let mut input = std::io::BufReader::new(std::io::stdin());
            agent_work_hub::enrol(&state, &mut input, &mut std::io::stdout()).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Compact {
            config,
            all: _,
            dry_run,
        } => {
            let config = InstanceConfig::load(&config)?;
            let report = agent_host::compact_all(&config, dry_run).await?;
            print!("{report}");
            Ok(ExitCode::SUCCESS)
        }
        Command::Smoke {
            url,
            key_env,
            text,
            timeout_s,
            retry_window_s,
        } => {
            let key = std::env::var(&key_env).unwrap_or_default();
            if key.trim().is_empty() {
                anyhow::bail!("{key_env} is not set");
            }
            let options = agent_host::smoke::SmokeOptions {
                url,
                key: key.trim().to_owned(),
                text,
                timeout: std::time::Duration::from_secs(timeout_s),
                retry_window: std::time::Duration::from_secs(retry_window_s),
            };
            match agent_host::smoke::run(&options).await {
                Ok(agent_host::smoke::Outcome::Reply(reply)) => {
                    println!("{}", serde_json::json!({ "ok": true, "reply": reply }));
                    Ok(ExitCode::SUCCESS)
                }
                Ok(agent_host::smoke::Outcome::LoginRequired) => {
                    println!(
                        "{}",
                        serde_json::json!({ "ok": true, "warning": "login required: run agent-host login in the pod; turn skipped" })
                    );
                    Ok(ExitCode::SUCCESS)
                }
                Ok(agent_host::smoke::Outcome::Degraded(reason)) => {
                    println!(
                        "{}",
                        serde_json::json!({ "ok": true, "degraded": reason, "warning": "provider usage limit reached; health passed, turn not verified" })
                    );
                    Ok(ExitCode::SUCCESS)
                }
                Err(error) => {
                    println!("{}", serde_json::json!({ "ok": false, "error": error }));
                    Ok(ExitCode::FAILURE)
                }
            }
        }
        Command::Check { config } => {
            let config = InstanceConfig::load(&config)?;
            let runner = match &config.runner {
                agent_host::config::RunnerConfig::Fake => "fake",
                agent_host::config::RunnerConfig::CliStream(_) => "cli-stream",
                agent_host::config::RunnerConfig::CliRpc(_) => "cli-rpc",
            };
            println!(
                "instance {} runner {} channels {}",
                config.instance,
                runner,
                config
                    .channels
                    .keys()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(",")
            );
            Ok(ExitCode::SUCCESS)
        }
        Command::Turn {
            config,
            channel,
            conversation,
            generation,
            resume,
            repeat,
            json,
            prompt,
        } => {
            let config = InstanceConfig::load(&config)?;
            let runner = agent_host::build_runner(&config)?;
            if resume && matches!(config.runner, agent_host::config::RunnerConfig::CliRpc(_)) {
                anyhow::bail!(
                    "--resume needs a CLI that keeps the session id agent-host gives it; cli-rpc assigns its own"
                );
            }
            let handle = if resume {
                runner
                    .resume(SessionHandle {
                        id: SessionId::derive(&config.instance, &conversation, generation),
                        channel,
                        established: true,
                        native_id: None,
                        prompt: None,
                    })
                    .await?
            } else {
                runner
                    .start(SessionSpec::new(conversation.clone(), channel).with_id(
                        SessionId::derive(&config.instance, &conversation, generation),
                    ))
                    .await?
            };
            let prompt = prompt.join(" ");
            let mut failed = false;
            for index in 0..repeat {
                let started = Instant::now();
                let mut first_event = None;
                let mut first_text = None;
                let mut stream = runner
                    .turn(handle.id.clone(), TurnInput::text(prompt.clone()))
                    .await?;
                while let Some(event) = stream.next().await {
                    first_event.get_or_insert_with(|| started.elapsed());
                    if matches!(event, Event::TextDelta { .. }) {
                        first_text.get_or_insert_with(|| started.elapsed());
                    }
                    if json {
                        println!("{}", serde_json::to_string(&event)?);
                    } else if let Event::TextDelta { text } = &event {
                        print!("{text}");
                    }
                    if event.is_terminal() {
                        failed |= matches!(event, Event::Failed { .. });
                        if !json {
                            match &event {
                                Event::Failed { kind, message } => {
                                    println!("\n[failed {kind:?}] {message}");
                                }
                                _ => println!(),
                            }
                        }
                        break;
                    }
                }
                let millis = |value: Option<std::time::Duration>| {
                    value.map_or(-1, |value| {
                        i64::try_from(value.as_millis()).unwrap_or(i64::MAX)
                    })
                };
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "turn": index + 1,
                        "first_event_ms": millis(first_event),
                        "first_text_ms": millis(first_text),
                        "total_ms": millis(Some(started.elapsed())),
                    })
                );
            }
            runner.shutdown().await;
            Ok(if failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            })
        }
    }
}

async fn shutdown_signal() {
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = terminate => {}
    }
}

fn restrict_file_mode() {
    // SAFETY: umask(2) only changes this process's file creation mask and cannot fail.
    unsafe {
        libc::umask(0o077);
    }
}
