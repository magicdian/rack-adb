use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use radb::adb::Adb;
use radb::adb_shim::{
    filter_devices_output, has_explicit_target, is_devices_command, rewrite_args_for_alias,
};
use radb::config::{RadbConfig, config_file_path};
use radb::setup_tui::run_setup_tui;
use radb::shell::{
    activation_snippet, completion_items, deactivate_snippet, detect_shell, launch_shell,
};
use radb::transport::{cleanup_from_env, cleanup_runtime, resolve_alias_transport};

#[derive(Debug, Parser)]
#[command(
    name = "radb",
    version,
    about = "ADB context manager with shim shell experience",
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
    #[arg(index = 1)]
    alias: Option<String>,
    #[arg(long, global = true, help = "Override shell kind: bash or zsh")]
    shell: Option<String>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    Setup,
    #[command(name = "__internal-adb", hide = true)]
    InternalAdb {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    #[command(name = "__internal-alias-adb", hide = true)]
    InternalAliasAdb {
        alias: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    #[command(name = "__internal-activate", hide = true)]
    InternalActivate {
        alias: String,
    },
    #[command(name = "__internal-cleanup", hide = true)]
    InternalCleanup,
    #[command(name = "__internal-deactivate", hide = true)]
    InternalDeactivate,
    #[command(name = "__internal-complete", hide = true)]
    InternalComplete {
        #[arg(long)]
        with_status: bool,
    },
    #[command(name = "__internal-session-id", hide = true)]
    InternalSessionId,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Commands::Setup) => cmd_setup(),
        Some(Commands::InternalAdb { args }) => {
            let code = cmd_internal_adb(args)?;
            std::process::exit(code);
        }
        Some(Commands::InternalAliasAdb { alias, args }) => {
            let code = cmd_internal_alias_adb(&alias, args)?;
            std::process::exit(code);
        }
        Some(Commands::InternalActivate { alias }) => cmd_internal_activate(&alias),
        Some(Commands::InternalCleanup) => cmd_internal_cleanup(),
        Some(Commands::InternalDeactivate) => {
            print!("{}", deactivate_snippet());
            Ok(())
        }
        Some(Commands::InternalComplete { with_status }) => cmd_internal_complete(with_status),
        Some(Commands::InternalSessionId) => cmd_internal_session_id(),
        None => cmd_enter_shell(cli.alias.as_deref(), cli.shell.as_deref()),
    }
}

fn cmd_setup() -> Result<()> {
    let mut config = if let Some(existing) = RadbConfig::load_optional()? {
        existing
    } else {
        RadbConfig::new(find_adb_path()?.display().to_string())
    };

    if config.adb_path.trim().is_empty() {
        config.adb_path = find_adb_path()?.display().to_string();
    }

    let adb = Adb::new(&config.adb_path);
    run_setup_tui(&mut config, &adb)?;
    config.save()?;
    let path = config_file_path()?;
    println!("配置已保存到 {}", path.display());
    Ok(())
}

fn cmd_enter_shell(alias: Option<&str>, shell_override: Option<&str>) -> Result<()> {
    let config = RadbConfig::load()?;
    let adb = Adb::new(&config.adb_path);
    let shell_kind = detect_shell(shell_override, config.default_shell.as_deref());

    launch_shell(&config, &adb, shell_kind, alias)?;
    Ok(())
}

fn cmd_internal_activate(alias: &str) -> Result<()> {
    let config = RadbConfig::load()?;
    let adb = Adb::new(&config.adb_path);
    cleanup_from_env(&adb);
    let transport = resolve_alias_transport(&config, alias, &adb)?;
    print!("{}", activation_snippet(&transport));
    Ok(())
}

fn cmd_internal_cleanup() -> Result<()> {
    let adb_path = std::env::var("RADB_REAL_ADB")
        .ok()
        .map(PathBuf::from)
        .or_else(|| RadbConfig::load().ok().map(|c| PathBuf::from(c.adb_path)));

    if let Some(path) = adb_path {
        let adb = Adb::new(path);
        cleanup_from_env(&adb);
    }
    Ok(())
}

fn cmd_internal_complete(with_status: bool) -> Result<()> {
    let config = RadbConfig::load()?;
    let adb = Adb::new(&config.adb_path);
    let lines = completion_items(&config, &adb, with_status)?;
    for line in lines {
        println!("{line}");
    }
    Ok(())
}

fn cmd_internal_session_id() -> Result<()> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let nonce: u64 = rand::random();
    println!("radb-{now:x}-{nonce:016x}");
    Ok(())
}

fn cmd_internal_adb(args: Vec<String>) -> Result<i32> {
    let adb_path = std::env::var("RADB_REAL_ADB")
        .ok()
        .map(PathBuf::from)
        .or_else(|| {
            RadbConfig::load()
                .ok()
                .map(|cfg| PathBuf::from(cfg.adb_path))
        })
        .ok_or_else(|| anyhow::anyhow!("missing RADB_REAL_ADB and failed to load config"))?;

    let active_target = std::env::var("RADB_ACTIVE_TARGET").ok();
    if active_target.as_deref().unwrap_or_default().is_empty() {
        return run_passthrough_status(&adb_path, &args);
    }

    let resolved_target = active_target.expect("checked above");
    run_alias_bound_adb(&adb_path, &args, &resolved_target)
}

fn cmd_internal_alias_adb(alias: &str, args: Vec<String>) -> Result<i32> {
    if args.is_empty() {
        eprintln!("usage: {alias} <adb-args...>");
        eprintln!("hint: run `radb {alias}` to enter an interactive alias shell");
        return Ok(1);
    }

    let config = RadbConfig::load()?;
    let adb_path = PathBuf::from(&config.adb_path);
    let adb = Adb::new(&config.adb_path);
    let transport = resolve_alias_transport(&config, alias, &adb)?;

    let run_result = run_alias_bound_adb(&adb_path, &args, &transport.resolved_target);
    cleanup_runtime(&adb, &transport);
    run_result
}

fn run_alias_bound_adb(adb_path: &PathBuf, args: &[String], resolved_target: &str) -> Result<i32> {
    if is_devices_command(args) {
        let output = Command::new(adb_path)
            .args(args)
            .output()
            .with_context(|| format!("failed to run adb at {}", adb_path.display()))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        print!("{}", filter_devices_output(&stdout, resolved_target));
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        return Ok(output.status.code().unwrap_or(1));
    }

    let rewritten = if has_explicit_target(args) {
        args.to_vec()
    } else {
        rewrite_args_for_alias(args, resolved_target)
    };
    run_passthrough_status(adb_path, &rewritten)
}

fn run_passthrough_status(adb_path: &PathBuf, args: &[String]) -> Result<i32> {
    let status = Command::new(adb_path)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .with_context(|| format!("failed to run adb at {}", adb_path.display()))?;
    Ok(status.code().unwrap_or(1))
}

fn find_adb_path() -> Result<PathBuf> {
    which::which("adb")
        .context("unable to locate adb from PATH; please install Android platform-tools")
}
