use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use tempfile::TempDir;

use crate::adb::Adb;
use crate::adb_shim::write_shim_scripts;
use crate::config::{DeviceProfile, RadbConfig};
use crate::discovery::{ForwardEntry, parse_devices_output, parse_forward_output};
use crate::transport::ResolvedTransport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    Bash,
    Zsh,
}

impl ShellKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ShellKind::Bash => "bash",
            ShellKind::Zsh => "zsh",
        }
    }
}

pub fn detect_shell(explicit: Option<&str>, config_default: Option<&str>) -> ShellKind {
    if let Some(value) = explicit.or(config_default) {
        return parse_shell_kind(value).unwrap_or(ShellKind::Zsh);
    }

    if let Ok(shell) = std::env::var("SHELL") {
        return parse_shell_kind(&shell).unwrap_or(ShellKind::Zsh);
    }

    ShellKind::Zsh
}

pub fn launch_shell(
    config: &RadbConfig,
    adb: &Adb,
    shell_kind: ShellKind,
    initial_alias: Option<&str>,
) -> Result<()> {
    let radb_exe = std::env::current_exe().context("failed to resolve current executable path")?;
    let temp = tempfile::tempdir().context("failed to create temporary shell workspace")?;
    let shim_dir = temp.path().join("bin");
    write_shim_scripts(
        &shim_dir,
        &radb_exe,
        config.profiles.keys().cloned().collect::<Vec<_>>(),
    )?;

    let init_path = write_init_script(
        &temp,
        shell_kind,
        adb.path(),
        &radb_exe,
        &shim_dir,
        initial_alias,
    )?;
    let status = match shell_kind {
        ShellKind::Bash => launch_bash(&temp, &init_path),
        ShellKind::Zsh => launch_zsh(&temp, &init_path),
    }?;

    if !status.success() {
        bail!("shell exited with non-zero status: {status}");
    }
    Ok(())
}

pub fn activation_snippet(transport: &ResolvedTransport) -> String {
    let mut script = String::new();
    script.push_str("unset RADB_FORWARD_RUNTIME_KEY RADB_FORWARD_LOCAL_PORT RADB_FORWARD_REMOTE_PORT RADB_FORWARD_UPSTREAM\n");
    script.push_str(&format!(
        "export RADB_ACTIVE_ALIAS={}\n",
        sh_quote(&transport.alias)
    ));
    script.push_str(&format!(
        "export RADB_ACTIVE_TARGET={}\n",
        sh_quote(&transport.resolved_target)
    ));
    script.push_str(&format!(
        "export RADB_ACTIVE_KIND={}\n",
        sh_quote(&transport.kind)
    ));

    if let Some(forward) = &transport.forward {
        script.push_str(&format!(
            "export RADB_FORWARD_RUNTIME_KEY={}\n",
            sh_quote(&forward.key)
        ));
        script.push_str(&format!(
            "export RADB_FORWARD_LOCAL_PORT={}\n",
            forward.local_port
        ));
        script.push_str(&format!(
            "export RADB_FORWARD_REMOTE_PORT={}\n",
            forward.remote_port
        ));
        script.push_str(&format!(
            "export RADB_FORWARD_UPSTREAM={}\n",
            sh_quote(&forward.upstream_target)
        ));
    }

    script.push_str("__radb_update_prompt\n");
    script
}

pub fn deactivate_snippet() -> &'static str {
    "unset RADB_ACTIVE_ALIAS RADB_ACTIVE_TARGET RADB_ACTIVE_KIND RADB_FORWARD_RUNTIME_KEY RADB_FORWARD_LOCAL_PORT RADB_FORWARD_REMOTE_PORT RADB_FORWARD_UPSTREAM\n__radb_update_prompt\n"
}

pub fn completion_items(config: &RadbConfig, adb: &Adb, with_status: bool) -> Result<Vec<String>> {
    let devices = adb.run_stdout(["devices"]).unwrap_or_default();
    let online_targets: HashSet<String> = parse_devices_output(&devices)
        .into_iter()
        .filter(|device| device.state == "device")
        .map(|device| device.target)
        .collect();
    let forward_raw = adb.run_stdout(["forward", "--list"]).unwrap_or_default();
    let forward_entries = parse_forward_output(&forward_raw);
    let active_alias = std::env::var("RADB_ACTIVE_ALIAS").ok();

    let mut result = Vec::with_capacity(config.profiles.len());
    for (alias, profile) in &config.profiles {
        let status = if active_alias.as_deref() == Some(alias.as_str()) {
            "online"
        } else {
            profile_status(profile, &online_targets, &forward_entries)
        };
        if with_status {
            result.push(format!("{alias}\t{status}"));
        } else {
            result.push(alias.clone());
        }
    }
    Ok(result)
}

fn write_init_script(
    temp: &TempDir,
    shell_kind: ShellKind,
    adb_path: &Path,
    radb_exe: &Path,
    shim_dir: &Path,
    initial_alias: Option<&str>,
) -> Result<PathBuf> {
    let init_path = temp.path().join("radb_init.sh");
    let mut script = String::new();

    script.push_str(&format!(
        "export RADB_REAL_ADB={}\n",
        sh_quote(&adb_path.display().to_string())
    ));
    script.push_str(&format!(
        "export PATH={}:$PATH\n",
        sh_quote(&shim_dir.display().to_string())
    ));
    script.push_str("export RADB_SHELL_PID=${RADB_SHELL_PID:-$$}\n");
    script.push_str("export RADB_HOST_KIND=${RADB_HOST_KIND:-unix-shim}\n");
    script.push_str(&format!(
        r#"
if [ -z "${{RADB_SESSION_ID:-}}" ]; then
  RADB_SESSION_ID="$("{radb}" __internal-session-id 2>/dev/null || true)"
  if [ -z "${{RADB_SESSION_ID:-}}" ]; then
    RADB_SESSION_ID="radb-${{RADB_SHELL_PID}}"
  fi
  export RADB_SESSION_ID
fi
"#,
        radb = radb_exe.display()
    ));

    script.push_str(
        r#"
if [ -z "${RADB_BASE_PROMPT_SET:-}" ]; then
  export RADB_BASE_PROMPT_SET=1
  export RADB_BASE_PS1="${PS1-}"
  export RADB_BASE_PROMPT="${PROMPT-}"
fi

__radb_update_prompt() {
  local prefix
  if [ -n "${RADB_ACTIVE_ALIAS:-}" ]; then
    prefix="(radb:${RADB_ACTIVE_ALIAS}) "
  else
    prefix="(radb) "
  fi
  if [ -n "${BASH_VERSION:-}" ]; then
    PS1="${prefix}${RADB_BASE_PS1}"
  elif [ -n "${ZSH_VERSION:-}" ]; then
    PROMPT="${prefix}${RADB_BASE_PROMPT}"
  fi
}
"#,
    );

    if let Some(alias) = initial_alias {
        script.push_str(&format!(
            r#"
if ! eval "$("{radb}" __internal-activate {alias})"; then
  echo "failed to activate alias {raw_alias}" >&2
  exit 1
fi
"#,
            radb = radb_exe.display(),
            alias = sh_quote(alias),
            raw_alias = alias
        ));
    } else {
        script.push_str("unset RADB_ACTIVE_ALIAS RADB_ACTIVE_TARGET RADB_ACTIVE_KIND RADB_FORWARD_RUNTIME_KEY RADB_FORWARD_LOCAL_PORT RADB_FORWARD_REMOTE_PORT RADB_FORWARD_UPSTREAM\n");
        script.push_str("__radb_update_prompt\n");
    }

    script.push_str(&format!(
        r#"
chdev() {{
  if [ "${{1:-}}" = "--clear" ]; then
    if [ "$#" -ne 1 ]; then
      echo "usage: chdev --clear" >&2
      return 1
    fi
    "{radb}" __internal-cleanup >/dev/null 2>&1 || true
    eval "$("{radb}" __internal-deactivate)"
    return 0
  fi
  if [ "$#" -ne 1 ] || [ -z "${{1:-}}" ]; then
    echo "usage: chdev <alias> | chdev --clear" >&2
    return 1
  fi
  "{radb}" __internal-cleanup >/dev/null 2>&1 || true
  eval "$("{radb}" __internal-activate "$1")"
}}

deactivate() {{
  "{radb}" __internal-cleanup >/dev/null 2>&1 || true
  eval "$("{radb}" __internal-deactivate)"
  exit
}}

trap '"{radb}" __internal-cleanup >/dev/null 2>&1 || true' EXIT
"#,
        radb = radb_exe.display()
    ));

    match shell_kind {
        ShellKind::Bash => {
            script.push_str(&format!(
                "complete -W \"--clear $({} __internal-complete)\" chdev\n",
                radb_exe.display()
            ));
        }
        ShellKind::Zsh => {
            script.push_str(&format!(
                r#"
_radb_chdev_complete() {{
  setopt local_options no_list_packed
  local line alias device_state
  local -a aliases
  local -a descriptions
  aliases+=("--clear")
  descriptions+=("--clear -- reset to (radb)")
  while IFS=$'\t' read -r alias device_state; do
    [ -z "$alias" ] && continue
    aliases+=("$alias")
    descriptions+=("$alias -- ${{device_state:-unknown}}")
  done <<< "$({radb} __internal-complete --with-status)"
  compadd -1 -l -d descriptions -a aliases
}}
autoload -U compinit
compinit -u
zstyle ':completion:*' list-packed false
compdef _radb_chdev_complete chdev
"#,
                radb = radb_exe.display()
            ));
        }
    }

    script.push_str("__radb_update_prompt\n");

    fs::write(&init_path, script)
        .with_context(|| format!("failed to write init script {}", init_path.display()))?;
    Ok(init_path)
}

fn launch_bash(temp: &TempDir, init_path: &Path) -> Result<std::process::ExitStatus> {
    let rcfile = temp.path().join(".radb_bashrc");
    let content = format!(
        "if [ -f \"$HOME/.bashrc\" ]; then source \"$HOME/.bashrc\"; fi\nsource {}\n",
        sh_quote(&init_path.display().to_string())
    );
    fs::write(&rcfile, content).with_context(|| format!("failed to write {}", rcfile.display()))?;

    let status = Command::new("bash")
        .arg("--rcfile")
        .arg(&rcfile)
        .arg("-i")
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .context("failed to launch bash")?;
    Ok(status)
}

fn launch_zsh(temp: &TempDir, init_path: &Path) -> Result<std::process::ExitStatus> {
    let zdotdir = temp.path().join("zdotdir");
    fs::create_dir_all(&zdotdir)
        .with_context(|| format!("failed to create {}", zdotdir.display()))?;
    let zshrc = zdotdir.join(".zshrc");
    let content = format!(
        "if [ -f \"$HOME/.zshrc\" ]; then source \"$HOME/.zshrc\"; fi\nsource {}\n",
        sh_quote(&init_path.display().to_string())
    );
    fs::write(&zshrc, content).with_context(|| format!("failed to write {}", zshrc.display()))?;

    let status = Command::new("zsh")
        .arg("-i")
        .env("ZDOTDIR", &zdotdir)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .context("failed to launch zsh")?;
    Ok(status)
}

fn parse_shell_kind(value: &str) -> Option<ShellKind> {
    let lower = value.to_ascii_lowercase();
    if lower.contains("bash") {
        return Some(ShellKind::Bash);
    }
    if lower.contains("zsh") {
        return Some(ShellKind::Zsh);
    }
    None
}

fn profile_status(
    profile: &DeviceProfile,
    online_targets: &HashSet<String>,
    forward_entries: &[ForwardEntry],
) -> &'static str {
    match profile {
        DeviceProfile::Usb { serial } => {
            if online_targets.contains(serial) {
                "online"
            } else {
                "offline"
            }
        }
        DeviceProfile::TcpDirect { host, port } => {
            let endpoint = format!("{host}:{port}");
            if online_targets.contains(&endpoint) {
                "online"
            } else {
                "not-connected"
            }
        }
        DeviceProfile::TcpForward { via, remote_port } => {
            let upstream = via.to_endpoint();
            let matching = forward_entries.iter().filter(|entry| {
                entry.upstream_target == upstream && entry.remote_port == *remote_port
            });

            for entry in matching {
                let local_target = format!("127.0.0.1:{}", entry.local_port);
                if online_targets.contains(&local_target) {
                    return "online";
                }
            }
            "not-connected"
        }
    }
}

fn sh_quote(value: &str) -> String {
    let escaped = value.replace('\'', "'\"'\"'");
    format!("'{escaped}'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::UpstreamRef;
    use crate::transport::ForwardRuntime;

    #[test]
    fn activation_exports_include_forward_metadata() {
        let transport = ResolvedTransport {
            alias: "box_debug".to_string(),
            kind: "tcp-forward".to_string(),
            resolved_target: "127.0.0.1:6100".to_string(),
            forward: Some(ForwardRuntime {
                key: "runtime-key".to_string(),
                upstream_target: "R3CT30XXXX".to_string(),
                remote_port: 5555,
                local_port: 6100,
            }),
        };
        let snippet = activation_snippet(&transport);
        assert!(snippet.contains("RADB_ACTIVE_ALIAS"));
        assert!(snippet.contains("RADB_FORWARD_LOCAL_PORT=6100"));
    }

    #[test]
    fn detects_shell_by_name() {
        assert_eq!(detect_shell(Some("bash"), None), ShellKind::Bash);
        assert_eq!(detect_shell(Some("zsh"), None), ShellKind::Zsh);
    }

    #[test]
    fn forward_profile_status_is_online_when_matching_local_target_connected() {
        let profile = DeviceProfile::TcpForward {
            via: UpstreamRef::Usb {
                serial: "R3CT30XXXX".to_string(),
            },
            remote_port: 6668,
        };
        let online_targets = HashSet::from(["127.0.0.1:6100".to_string()]);
        let forwards = vec![ForwardEntry {
            upstream_target: "R3CT30XXXX".to_string(),
            local_port: 6100,
            remote_port: 6668,
        }];

        let status = profile_status(&profile, &online_targets, &forwards);
        assert_eq!(status, "online");
    }

    #[test]
    fn init_script_supports_chdev_clear() {
        let temp = tempfile::tempdir().expect("temp");
        let init_path = write_init_script(
            &temp,
            ShellKind::Zsh,
            Path::new("/usr/bin/adb"),
            Path::new("/usr/local/bin/radb"),
            temp.path(),
            None,
        )
        .expect("init");
        let content = fs::read_to_string(init_path).expect("read");
        assert!(content.contains("chdev --clear"));
        assert!(content.contains("__internal-deactivate"));
        assert!(content.contains("--clear -- reset to (radb)"));
    }
}
