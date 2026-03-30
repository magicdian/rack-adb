use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub fn write_shim_script(dir: &Path, radb_exe: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dir)
        .with_context(|| format!("failed to create shim directory {}", dir.display()))?;
    let script_path = dir.join("adb");
    let script = format!(
        "#!/usr/bin/env bash\nexec \"{}\" __internal-adb \"$@\"\n",
        radb_exe.display()
    );
    fs::write(&script_path, script)
        .with_context(|| format!("failed to write shim script {}", script_path.display()))?;
    let mut perms = fs::metadata(&script_path)
        .with_context(|| format!("failed to inspect {}", script_path.display()))?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script_path, perms)
        .with_context(|| format!("failed to set executable bit on {}", script_path.display()))?;
    Ok(script_path)
}

pub fn has_explicit_target(args: &[String]) -> bool {
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-d" | "-e" | "-t" | "--serial" => return true,
            "-s" => return true,
            value if value.starts_with("-s") => return true,
            _ => i += 1,
        }
    }
    false
}

pub fn is_devices_command(args: &[String]) -> bool {
    first_subcommand(args)
        .map(|cmd| cmd == "devices")
        .unwrap_or(false)
}

pub fn rewrite_args_for_alias(args: &[String], resolved_target: &str) -> Vec<String> {
    if has_explicit_target(args) {
        return args.to_vec();
    }

    let mut rewritten = Vec::with_capacity(args.len() + 2);
    rewritten.push("-s".to_string());
    rewritten.push(resolved_target.to_string());
    rewritten.extend(args.iter().cloned());
    rewritten
}

pub fn filter_devices_output(raw: &str, resolved_target: &str) -> String {
    let mut lines = Vec::new();
    let mut has_header = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("List of devices attached") {
            has_header = true;
            lines.push(line.to_string());
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        let first = trimmed.split_whitespace().next().unwrap_or_default();
        if first == resolved_target {
            lines.push(line.to_string());
        }
    }

    if !has_header {
        lines.insert(0, "List of devices attached".to_string());
    }
    lines.push(String::new());
    lines.join("\n")
}

fn first_subcommand(args: &[String]) -> Option<&str> {
    let mut i = 0usize;
    while i < args.len() {
        if args[i].starts_with('-') {
            i += if takes_value(&args[i]) { 2 } else { 1 };
            continue;
        }
        return Some(args[i].as_str());
    }
    None
}

fn takes_value(flag: &str) -> bool {
    matches!(
        flag,
        "-s" | "-H" | "-P" | "-L" | "-p" | "--one-device" | "--serial" | "--transport-id"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_explicit_target_flags() {
        assert!(has_explicit_target(&[
            "-s".into(),
            "abc".into(),
            "shell".into()
        ]));
        assert!(has_explicit_target(&["-d".into(), "shell".into()]));
        assert!(!has_explicit_target(&["shell".into()]));
    }

    #[test]
    fn rewrites_args_with_default_target() {
        let rewritten = rewrite_args_for_alias(&["shell".into()], "R3CT30XXXX");
        assert_eq!(rewritten, vec!["-s", "R3CT30XXXX", "shell"]);
    }

    #[test]
    fn filters_devices_output_for_target_only() {
        let raw = "List of devices attached\nR3CT30XXXX\tdevice\n192.168.10.23:5555\tdevice\n";
        let filtered = filter_devices_output(raw, "R3CT30XXXX");
        assert!(filtered.contains("R3CT30XXXX"));
        assert!(!filtered.contains("192.168.10.23:5555"));
    }
}
