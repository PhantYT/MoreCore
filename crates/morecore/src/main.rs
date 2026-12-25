//! MoreCore server binary: loads the configuration from the working directory, starts the network
//! runtime and runs the game loop on the main thread.

use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use morecore_server::config::{ConfigError, ProxyMode, ServerConfig};
use morecore_server::game::{Game, GameEvent};
use morecore_server::net::status::{StatusStatic, load_favicon};
use morecore_server::net::{NetShared, listen};
use tokio::sync::watch;

mod bridge_doctor;
mod bridge_preflight;
mod chest_recover;
mod nether_fortress_plan;
mod nether_preview;
mod owned_java;
mod paper_plan;
mod pinned_vault;
mod plugin_plan;
mod world_import;
mod world_inspect;
mod world_player_stage;
mod world_upgrade;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    let result = match command.as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("chest-recover") => match chest_recover::parse(args) {
            Ok(chest_recover::Command::Help) => {
                print!("{}", chest_recover::HELP);
                return;
            }
            Ok(command) => Some(chest_recover::run(command)),
            Err(error) => {
                eprintln!("{error}\n{}", chest_recover::HELP);
                std::process::exit(2);
            }
        },
        Some("bridge-preflight") => Some(bridge_preflight::run(args)),
        Some("bridge-doctor") => {
            let (Some(home), None) = (args.next(), args.next()) else {
                eprintln!("{}", bridge_doctor::USAGE);
                std::process::exit(2);
            };
            if home == "--help" {
                println!("{}", bridge_doctor::USAGE);
                return;
            }
            match bridge_doctor::inspect(Path::new(&home)) {
                Ok(report) => print!("{report}"),
                Err(error) => {
                    eprintln!("JDK layout check refused: {error}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Some("plugin-plan") => {
            let mut args = args.peekable();
            if args.len() == 1 && args.peek().is_some_and(|arg| arg == "--help") {
                println!("{}", plugin_plan::USAGE);
                return;
            }
            match plugin_plan::run(args) {
                Ok(report) => print!("{report}"),
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Some("paper-plan") => {
            let mut args = args.peekable();
            if args.len() == 1 && args.peek().is_some_and(|arg| arg == "--help") {
                println!("{}", paper_plan::USAGE);
                return;
            }
            match paper_plan::run(args) {
                Ok(report) => print!("{report}"),
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Some("nether-preview") => Some(nether_preview::run(args)),
        Some("nether-diagnostic-relight") => Some(nether_preview::run_diagnostic_relight(args)),
        Some("coast-scratch-export") => Some(nether_preview::run_coast_scratch_export(args)),
        Some("nether-fortress-plan") => Some(nether_fortress_plan::run(args)),
        Some("nether-preview-nbt") => {
            let mut args = args.peekable();
            if args.len() == 1 && args.peek().is_some_and(|arg| arg == "--help") {
                println!("{}", nether_preview::NBT_USAGE);
                return;
            }
            let outcome = nether_preview::run_nbt(args).and_then(|bytes| {
                std::io::stdout()
                    .lock()
                    .write_all(&bytes)
                    .map_err(|error| error.to_string())
            });
            if let Err(error) = outcome {
                eprintln!("{error}");
                std::process::exit(1);
            }
            return;
        }
        Some("world-inspect") => {
            let first = args.next();
            let deep = first.as_deref() == Some(std::ffi::OsStr::new("--deep"));
            let players = first.as_deref() == Some(std::ffi::OsStr::new("--players"));
            let path = if deep || players { args.next() } else { first };
            let path = path.filter(|_| args.next().is_none()).unwrap_or_else(|| {
                eprintln!("Usage: morecore world-inspect [--deep | --players] <world-directory>");
                std::process::exit(2);
            });
            Some(if deep {
                world_inspect::inspect_deep(Path::new(&path))
            } else if players {
                world_inspect::inspect_players(Path::new(&path))
            } else {
                world_inspect::inspect(Path::new(&path))
            })
        }
        Some("world-player-stage") => {
            fn usage() -> ! {
                eprintln!(
                    "Usage: morecore world-player-stage [--write | --dry-run] <source-world> <new-directory>\n       morecore world-player-stage --verify <source-world> <existing-stage>"
                );
                std::process::exit(2)
            }
            let first = args.next();
            let write = first.as_deref() == Some(std::ffi::OsStr::new("--write"));
            let explicit_dry = first.as_deref() == Some(std::ffi::OsStr::new("--dry-run"));
            let verify = first.as_deref() == Some(std::ffi::OsStr::new("--verify"));
            let source = if write || explicit_dry || verify {
                args.next()
            } else {
                first
            };
            let (Some(source), Some(destination), None) = (source, args.next(), args.next()) else {
                usage();
            };
            let (source, destination) = (Path::new(&source), Path::new(&destination));
            Some(if verify {
                world_player_stage::verify(source, destination)
            } else {
                world_player_stage::stage(source, destination, write)
            })
        }
        Some("world-check-spawn") => {
            const HELP: &str = "Usage: morecore world-check-spawn [--saved | --column <overworld|nether|end> <X> <Z> | --near <overworld|nether|end> <X> <Y> <Z> | --nearby <overworld|nether|end> <X> <Y> <Z> | <overworld|nether|end> <X> <Y> <Z>] <source-world>";
            fn usage() -> ! {
                eprintln!("{HELP}");
                std::process::exit(2)
            }
            let dimension = args
                .next()
                .and_then(|s| s.into_string().ok())
                .unwrap_or_else(|| usage());
            if dimension == "--help" && args.next().is_none() {
                println!("{HELP}");
                return;
            }
            if dimension == "--saved" {
                let (Some(source), None) = (args.next(), args.next()) else {
                    usage();
                };
                Some(world_import::check_saved_spawn(Path::new(&source)))
            } else if dimension == "--column" {
                let mut next = || {
                    args.next()
                        .and_then(|s| s.into_string().ok())
                        .unwrap_or_else(|| usage())
                };
                let dimension = next();
                if !matches!(dimension.as_str(), "overworld" | "nether" | "end") {
                    usage();
                }
                let x = next().parse::<i32>().unwrap_or_else(|_| usage());
                let z = next().parse::<i32>().unwrap_or_else(|_| usage());
                let (Some(source), None) = (args.next(), args.next()) else {
                    usage();
                };
                Some(world_import::find_spawn_column(
                    Path::new(&source),
                    &dimension,
                    x,
                    z,
                ))
            } else if matches!(dimension.as_str(), "--near" | "--nearby") {
                let nearby = dimension == "--nearby";
                let dimension = args
                    .next()
                    .and_then(|s| s.into_string().ok())
                    .unwrap_or_else(|| usage());
                if !matches!(dimension.as_str(), "overworld" | "nether" | "end") {
                    usage();
                }
                let spawn = std::array::from_fn(|_| {
                    args.next()
                        .and_then(|s| s.to_str()?.parse::<i32>().ok())
                        .unwrap_or_else(|| usage())
                });
                let (Some(source), None) = (args.next(), args.next()) else {
                    usage();
                };
                Some(if nearby {
                    world_import::find_spawn_nearby(Path::new(&source), &dimension, spawn)
                } else {
                    world_import::find_spawn_near(Path::new(&source), &dimension, spawn)
                })
            } else {
                if !matches!(dimension.as_str(), "overworld" | "nether" | "end") {
                    usage();
                }
                let spawn = std::array::from_fn(|_| {
                    args.next()
                        .and_then(|s| s.to_str()?.parse::<i32>().ok())
                        .unwrap_or_else(|| usage())
                });
                let (Some(source), None) = (args.next(), args.next()) else {
                    usage();
                };
                Some(world_import::check_spawn(Path::new(&source), &dimension, spawn))
            }
        }
        Some("world-relocate-managed-spawn") => {
            fn usage() -> ! {
                eprintln!(
                    "Usage: morecore world-relocate-managed-spawn --write [--group] <overworld|nether|end> <X> <Y> <Z> <server-instance>"
                );
                std::process::exit(2)
            }
            if args.next().as_deref() != Some(std::ffi::OsStr::new("--write")) {
                usage();
            }
            let first = args
                .next()
                .and_then(|s| s.into_string().ok())
                .unwrap_or_else(|| usage());
            let grouped = first == "--group";
            let dimension = if grouped {
                args.next()
                    .and_then(|s| s.into_string().ok())
                    .unwrap_or_else(|| usage())
            } else {
                first
            };
            let pos = std::array::from_fn(|_| {
                args.next()
                    .and_then(|s| s.to_str()?.parse::<i32>().ok())
                    .unwrap_or_else(|| usage())
            });
            let (Some(instance), None) = (args.next(), args.next()) else {
                usage();
            };
            Some(
                morecore_server::game::persistent_level::relocate_managed_pregen_spawn(
                    Path::new(&instance),
                    &dimension,
                    pos,
                    grouped,
                ),
            )
        }
        Some("world-check-managed-spawn") => {
            fn usage() -> ! {
                eprintln!(
                    "Usage: morecore world-check-managed-spawn [--group] <overworld|nether|end> <server-instance>"
                );
                std::process::exit(2)
            }
            let first = args
                .next()
                .and_then(|s| s.into_string().ok())
                .unwrap_or_else(|| usage());
            let grouped = first == "--group";
            let dimension = if grouped {
                args.next()
                    .and_then(|s| s.into_string().ok())
                    .unwrap_or_else(|| usage())
            } else {
                first
            };
            let (Some(instance), None) = (args.next(), args.next()) else {
                usage();
            };
            Some(
                morecore_server::game::persistent_level::check_managed_pregen_spawn(
                    Path::new(&instance),
                    &dimension,
                    grouped,
                ),
            )
        }
        Some("world-check-nether-gap") => {
            fn usage() -> ! {
                eprintln!(
                    "Usage: morecore world-check-nether-gap <chunk-X> <chunk-Z> <stopped-source-world> [--compare-scratch]"
                );
                std::process::exit(2)
            }
            let mut coord = || {
                args.next()
                    .and_then(|s| s.to_str()?.parse::<i32>().ok())
                    .unwrap_or_else(|| usage())
            };
            let (x, z) = (coord(), coord());
            let Some(source) = args.next() else {
                usage();
            };
            let compare = match (args.next(), args.next()) {
                (None, None) => false,
                (Some(flag), None) if flag == "--compare-scratch" => true,
                _ => usage(),
            };
            Some(
                morecore_server::game::persistent_level::inspect_pregen_nether_gap(
                    Path::new(&source),
                    x,
                    z,
                    compare,
                ),
            )
        }
        Some("world-compare-nether-center") => {
            fn usage() -> ! {
                eprintln!(
                    "Usage: morecore world-compare-nether-center <chunk-X> <chunk-Z> <stopped-source-world> [--section <0..7>] [--biomes]"
                );
                std::process::exit(2)
            }
            let mut coord = || {
                args.next()
                    .and_then(|s| s.to_str()?.parse::<i32>().ok())
                    .unwrap_or_else(|| usage())
            };
            let (x, z) = (coord(), coord());
            let source = args.next().unwrap_or_else(|| usage());
            let mut section = None;
            let mut biomes = false;
            while let Some(flag) = args.next() {
                match flag.to_str() {
                    Some("--section") if section.is_none() => {
                        section = Some(
                            args.next()
                                .and_then(|s| s.to_str()?.parse::<u8>().ok())
                                .filter(|&n| n < 8)
                                .unwrap_or_else(|| usage()),
                        );
                    }
                    Some("--biomes") if !biomes => biomes = true,
                    _ => usage(),
                }
            }
            Some(
                morecore_server::game::persistent_level::compare_pregen_nether_center_with_options(
                    Path::new(&source),
                    x,
                    z,
                    section,
                    biomes,
                ),
            )
        }
        Some("world-check-edit") => {
            fn usage() -> ! {
                eprintln!(
                    "Usage: morecore world-check-edit <overworld|nether|end> <X> <Y> <Z> <source-world>"
                );
                std::process::exit(2)
            }
            let dimension = args
                .next()
                .and_then(|s| s.into_string().ok())
                .unwrap_or_else(|| usage());
            let pos = std::array::from_fn(|_| {
                args.next()
                    .and_then(|s| s.to_str()?.parse::<i32>().ok())
                    .unwrap_or_else(|| usage())
            });
            let (Some(source), None) = (args.next(), args.next()) else {
                usage();
            };
            Some(
                morecore_server::game::persistent_level::inspect_pregen_terrain_edit(
                    Path::new(&source),
                    &dimension,
                    pos,
                ),
            )
        }
        Some("world-import") => {
            fn usage() -> ! {
                eprintln!(
                    "Usage: morecore world-import [--pregen-only [--dimension overworld|nether|end --spawn X Y Z | --multiworld [--overworld-spawn X Y Z] --nether-spawn X Y Z --end-spawn X Y Z]] <source-world> <new-destination-directory>"
                );
                std::process::exit(2)
            }
            let first = args.next();
            let pregen = first.as_deref() == Some(std::ffi::OsStr::new("--pregen-only"));
            let source = if pregen { args.next() } else { first };
            if pregen && source.as_deref() == Some(std::ffi::OsStr::new("--dimension")) {
                let dimension = args
                    .next()
                    .and_then(|s| s.into_string().ok())
                    .unwrap_or_else(|| usage());
                if !matches!(dimension.as_str(), "overworld" | "nether" | "end")
                    || args.next().as_deref() != Some(std::ffi::OsStr::new("--spawn"))
                {
                    usage();
                }
                let mut coord = || {
                    args.next()
                        .and_then(|s| s.to_str()?.parse::<i32>().ok())
                        .unwrap_or_else(|| usage())
                };
                let spawn = [coord(), coord(), coord()];
                let (Some(source), Some(destination), None) = (args.next(), args.next(), args.next()) else {
                    usage();
                };
                Some(world_import::import_dimension_at_spawn(
                    Path::new(&source),
                    Path::new(&destination),
                    &dimension,
                    spawn,
                ))
            } else if pregen && source.as_deref() == Some(std::ffi::OsStr::new("--multiworld")) {
                let mut args = args.peekable();
                let override_requested = args.next_if(|arg| arg == "--overworld-spawn").is_some();
                let mut spawn = |flag: Option<&str>| {
                    if flag.is_some_and(|flag| args.next().as_deref() != Some(std::ffi::OsStr::new(flag))) {
                        usage();
                    }
                    std::array::from_fn(|_| {
                        args.next()
                            .and_then(|s| s.to_str()?.parse::<i32>().ok())
                            .unwrap_or_else(|| usage())
                    })
                };
                let overworld_spawn = override_requested.then(|| spawn(None));
                let nether_spawn = spawn(Some("--nether-spawn"));
                let end_spawn = spawn(Some("--end-spawn"));
                let (Some(source), Some(destination), None) = (args.next(), args.next(), args.next()) else {
                    usage();
                };
                Some(world_import::import_group(
                    Path::new(&source),
                    Path::new(&destination),
                    overworld_spawn,
                    nether_spawn,
                    end_spawn,
                ))
            } else {
                let (Some(source), Some(destination), None) = (source, args.next(), args.next()) else {
                    usage();
                };
                let (source, destination) = (Path::new(&source), Path::new(&destination));
                Some(if pregen {
                    world_import::import_pregen(source, destination)
                } else {
                    world_import::import_world(source, destination)
                })
            }
        }
        Some("world-upgrade-prepare") => {
            let mut args = args.peekable();
            let dry_run = args.next_if(|arg| arg == "--dry-run").is_some();
            let (Some(source), Some(destination), None) = (args.next(), args.next(), args.next()) else {
                eprintln!(
                    "Usage: morecore world-upgrade-prepare [--dry-run] <source-world> <new-server-directory>"
                );
                std::process::exit(2);
            };
            let (source, destination) = (Path::new(&source), Path::new(&destination));
            Some(if dry_run {
                world_upgrade::check(source, destination)
            } else {
                world_upgrade::prepare(source, destination)
            })
        }
        Some("nogui" | "--nogui") if args.next().is_none() => None,
        None if command.is_none() => None,
        _ => {
            eprintln!(
                "Unknown MoreCore command or argument. Start with `morecore` or `morecore --nogui`, or supply a supported offline command."
            );
            std::process::exit(2);
        }
    };
    if let Some(result) = result {
        match result {
            Ok(report) => print!("{report}"),
            Err(error) => {
                eprintln!("World operation failed: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    init_logging();
    let started = Instant::now();
    let dir = match std::env::current_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("cannot read the working directory: {e}");
            std::process::exit(1);
        }
    };
    tracing::info!(
        "Starting MoreCore {} (1.16.5, 1.21.4, 1.21.11)",
        env!("CARGO_PKG_VERSION")
    );
    let config = match ServerConfig::load(&dir) {
        Ok(config) => Arc::new(config),
        Err(e @ ConfigError::Eula(_)) => {
            tracing::error!("{e}");
            std::process::exit(1);
        }
        Err(e) => {
            tracing::error!("Failed to load the configuration: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = run(&dir, config, started) {
        tracing::error!("{e}");
        std::process::exit(1);
    }
}

fn init_logging() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}

fn run(dir: &Path, config: Arc<ServerConfig>, started: Instant) -> Result<(), String> {
    warn_about_settings(&config);
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let net_threads = (cores / 4).max(2);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(net_threads)
        .thread_name("morecore-net")
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the network runtime: {e}"))?;

    let (events_tx, events_rx) = crossbeam_channel::unbounded::<GameEvent>();
    let status_static = StatusStatic {
        motd: morecore_text::legacy::parse(&config.motd),
        max_players: config.max_players,
        hide_online_players: config.hide_online_players,
        favicon: load_favicon(dir),
    };
    let access =
        morecore_server::net::access::AccessControl::start(dir, config.whitelist_enabled, events_tx.clone())?;
    let shared = Arc::new(NetShared::new(
        Arc::clone(&config),
        events_tx.clone(),
        status_static,
        access,
    )?);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    // Open the managed world and validate all startup state before accepting any connection.
    let mut game = Game::new(
        Arc::clone(&config),
        Arc::clone(&shared),
        events_rx,
        shutdown_tx,
        dir,
    )?;
    let owned_java = std::env::var_os("MORECORE_OWNED_JAVA_FIXTURE")
        .map(|java| {
            if !config.bind.ip().is_loopback() {
                return Err("owned Java fixture requires an explicit loopback bind".into());
            }
            let fixture = owned_java::OwnedJava::start(Path::new(&java))?;
            let replies = events_tx.clone();
            owned_java::OwnedJavaWorker::start(fixture, move |epoch, ticket, success| {
                let _ = replies.send(GameEvent::OwnedJavaPong(epoch, ticket, success));
            })
        })
        .transpose()?;
    if let Some(java) = &owned_java {
        game.set_owned_java_fixture(java.active(), Box::new(java.requester()));
        tracing::info!("Owned Java archive enabled (experimental fixture; Bukkit not enabled)");
    }
    let pinned_vault = std::env::var_os("MORECORE_PINNED_VAULT_DIR")
        .map(|bundle| {
            if !config.bind.ip().is_loopback()
                || config.online_mode
                || config.proxy != ProxyMode::None
                || config.proxy_protocol.is_some()
                || owned_java.is_some()
            {
                return Err(
                    "Pinned Vault requires a direct offline loopback bind and no other Java fixture".into(),
                );
            }
            pinned_vault::PinnedVault::start(Path::new(&bundle), events_tx.clone())
        })
        .transpose()?;
    if let Some(vault) = &pinned_vault {
        vault.install(&mut game);
        tracing::info!("Pinned local Vault 1.7.3-b131 enabled");
    }
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind(config.bind))
        .map_err(|e| format!("**** FAILED TO BIND TO PORT! {}: {e}", config.bind))?;
    let actual_bind = listener.local_addr().unwrap_or(config.bind);
    tracing::info!("Starting Minecraft server on {actual_bind}");
    runtime.spawn(listen(listener, Arc::clone(&shared), shutdown_rx.clone()));
    runtime.spawn(stop_on_signal(events_tx.clone()));
    spawn_console(events_tx);

    tracing::info!(
        "Done ({:.3}s)! For help, type \"help\"",
        started.elapsed().as_secs_f64()
    );
    let result = game
        .run()
        .map_err(|e| format!("world storage could not finish: {e}"));

    // Give the writers a moment to deliver the disconnect messages.
    runtime.shutdown_timeout(Duration::from_secs(3));
    // Dropping the last network reference drains the accepted access-list writes.
    drop(shared);
    let java_stop = owned_java.map_or(Ok(()), |java| {
        java.stop()?;
        tracing::info!("Owned Java archive disabled");
        Ok(())
    });
    let vault_stop = pinned_vault.map_or(Ok(()), |vault| {
        vault.stop()?;
        tracing::info!("Pinned local Vault disabled");
        Ok(())
    });
    tracing::info!("Stopped");
    result.and(java_stop).and(vault_stop)
}

fn warn_about_settings(config: &ServerConfig) {
    match &config.proxy {
        ProxyMode::None if !config.online_mode => {
            tracing::warn!("**** SERVER IS RUNNING IN OFFLINE/INSECURE MODE!");
            tracing::warn!("The server will make no attempt to authenticate usernames. Beware.");
        }
        ProxyMode::BungeeCord { tokens } if tokens.is_empty() => {
            tracing::warn!(
                "BungeeCord forwarding without BungeeGuard tokens: anyone who can reach this port"
            );
            tracing::warn!("can join as any player. Firewall the port or set proxy.bungeeguard-tokens.");
        }
        _ => {}
    }
}

/// Reads console commands from stdin on its own thread (blocking IO stays off the game thread).
fn spawn_console(events: crossbeam_channel::Sender<GameEvent>) {
    let spawned = std::thread::Builder::new()
        .name("morecore-console".into())
        .spawn(move || {
            let stdin = std::io::stdin();
            for line in stdin.lock().lines() {
                let Ok(line) = line else { break };
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let command = line.strip_prefix('/').unwrap_or(line).to_owned();
                if events.send(GameEvent::Console(command)).is_err() {
                    break;
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("cannot start the console reader: {e}");
    }
}

async fn stop_on_signal(events: crossbeam_channel::Sender<GameEvent>) {
    wait_for_signal().await;
    tracing::info!("Received a stop signal");
    let _ = events.send(GameEvent::Shutdown);
}

#[cfg(unix)]
async fn wait_for_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::terminate()) {
        Ok(mut term) => {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
        }
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

#[cfg(not(unix))]
async fn wait_for_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
