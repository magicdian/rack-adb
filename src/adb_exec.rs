use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result};

use crate::adb_shim::{
    filter_devices_output, has_explicit_target, is_devices_command, rewrite_args_for_alias,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutcome {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecIoMode {
    Inherit,
    Capture { stdin: Option<Vec<u8>> },
}

impl ExecIoMode {
    fn stdin_bytes(&self) -> Option<&[u8]> {
        match self {
            ExecIoMode::Inherit => None,
            ExecIoMode::Capture { stdin } => stdin.as_deref(),
        }
    }
}

pub fn run_plain_adb(adb_path: &Path, args: &[String], mode: ExecIoMode) -> Result<ExecOutcome> {
    match mode {
        ExecIoMode::Inherit => run_inherit(adb_path, args),
        ExecIoMode::Capture { stdin } => run_capture(adb_path, args, stdin.as_deref()),
    }
}

pub fn run_alias_bound_adb(
    adb_path: &Path,
    args: &[String],
    resolved_target: &str,
    mode: ExecIoMode,
) -> Result<ExecOutcome> {
    if is_devices_command(args) {
        let output = Command::new(adb_path)
            .args(args)
            .output()
            .with_context(|| format!("failed to run adb at {}", adb_path.display()))?;
        let filtered = filter_devices_output(&String::from_utf8_lossy(&output.stdout), resolved_target);
        let status = output.status.code().unwrap_or(1);

        if matches!(mode, ExecIoMode::Inherit) {
            print!("{filtered}");
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
            return Ok(ExecOutcome {
                status,
                stdout: Vec::new(),
                stderr: Vec::new(),
            });
        }

        return Ok(ExecOutcome {
            status,
            stdout: filtered.into_bytes(),
            stderr: output.stderr,
        });
    }

    let rewritten = if has_explicit_target(args) {
        args.to_vec()
    } else {
        rewrite_args_for_alias(args, resolved_target)
    };

    match mode {
        ExecIoMode::Inherit => run_inherit(adb_path, &rewritten),
        ExecIoMode::Capture { .. } => run_capture(adb_path, &rewritten, mode.stdin_bytes()),
    }
}

fn run_inherit(adb_path: &Path, args: &[String]) -> Result<ExecOutcome> {
    let status = Command::new(adb_path)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .with_context(|| format!("failed to run adb at {}", adb_path.display()))?;

    Ok(ExecOutcome {
        status: status.code().unwrap_or(1),
        stdout: Vec::new(),
        stderr: Vec::new(),
    })
}

fn run_capture(adb_path: &Path, args: &[String], stdin: Option<&[u8]>) -> Result<ExecOutcome> {
    if stdin.is_none() {
        let output = Command::new(adb_path)
            .args(args)
            .output()
            .with_context(|| format!("failed to run adb at {}", adb_path.display()))?;
        return Ok(ExecOutcome {
            status: output.status.code().unwrap_or(1),
            stdout: output.stdout,
            stderr: output.stderr,
        });
    }

    let mut child = Command::new(adb_path)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to run adb at {}", adb_path.display()))?;
    if let Some(input) = stdin
        && let Some(mut pipe) = child.stdin.take()
    {
        pipe.write_all(input)
            .with_context(|| format!("failed to write stdin for adb {}", adb_path.display()))?;
    }
    let output = child
        .wait_with_output()
        .with_context(|| format!("failed to collect adb output at {}", adb_path.display()))?;

    Ok(ExecOutcome {
        status: output.status.code().unwrap_or(1),
        stdout: output.stdout,
        stderr: output.stderr,
    })
}
