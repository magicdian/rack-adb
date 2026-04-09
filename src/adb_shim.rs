use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub fn write_shim_scripts(
    dir: &Path,
    radb_exe: &Path,
    aliases: impl IntoIterator<Item = String>,
) -> Result<PathBuf> {
    fs::create_dir_all(dir)
        .with_context(|| format!("failed to create shim directory {}", dir.display()))?;
    let script_path = dir.join("adb");
    let script = format!(
        "#!/usr/bin/env bash\nexec \"{}\" __internal-adb \"$@\"\n",
        radb_exe.display()
    );
    write_executable_script(&script_path, &script)?;

    for alias in aliases {
        let alias_script_path = dir.join(&alias);
        let alias_script = format!(
            "#!/usr/bin/env bash\nexec \"{}\" __internal-alias-adb \"{}\" \"$@\"\n",
            radb_exe.display(),
            alias
        );
        write_executable_script(&alias_script_path, &alias_script)?;
    }
    Ok(script_path)
}

fn write_executable_script(path: &Path, content: &str) -> Result<()> {
    fs::write(path, content)
        .with_context(|| format!("failed to write shim script {}", path.display()))?;
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(path)
            .with_context(|| format!("failed to inspect {}", path.display()))?
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms)
            .with_context(|| format!("failed to set executable bit on {}", path.display()))?;
    }
    Ok(())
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
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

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

    #[test]
    fn writes_alias_command_shims() {
        let dir = tempfile::tempdir().expect("temp dir");
        let adb_shim = write_shim_scripts(
            dir.path(),
            Path::new("/usr/local/bin/radb"),
            vec!["8676_android".to_string(), "box_debug".to_string()],
        )
        .expect("write shims");
        assert!(adb_shim.exists());
        assert!(dir.path().join("8676_android").exists());
        assert!(dir.path().join("box_debug").exists());

        let alias_content =
            fs::read_to_string(dir.path().join("8676_android")).expect("read alias script");
        assert!(alias_content.contains("__internal-alias-adb \"8676_android\""));

        #[cfg(unix)]
        {
            let mode = fs::metadata(dir.path().join("8676_android"))
                .expect("meta")
                .permissions()
                .mode();
            assert_eq!(mode & 0o111, 0o111);
        }
    }
}
