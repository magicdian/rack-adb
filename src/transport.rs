use std::collections::{HashMap, hash_map::DefaultHasher};
use std::fs::{self, File, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::adb::Adb;
use crate::config::{DeviceProfile, RadbConfig, UpstreamRef};
use crate::discovery::{parse_devices_output, parse_forward_output};

const ENV_SESSION_ID: &str = "RADB_SESSION_ID";
const ENV_SHELL_PID: &str = "RADB_SHELL_PID";
const ENV_HOST_KIND: &str = "RADB_HOST_KIND";
const ENV_FORWARD_RUNTIME_KEY: &str = "RADB_FORWARD_RUNTIME_KEY";
const ENV_FORWARD_LOCAL_PORT: &str = "RADB_FORWARD_LOCAL_PORT";
const ENV_FORWARD_REMOTE_PORT: &str = "RADB_FORWARD_REMOTE_PORT";
const ENV_FORWARD_UPSTREAM: &str = "RADB_FORWARD_UPSTREAM";

const RUNTIME_LOCK_TIMEOUT: Duration = Duration::from_secs(10);
const RUNTIME_LOCK_RETRY: Duration = Duration::from_millis(25);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardRuntime {
    pub key: String,
    pub upstream_target: String,
    pub remote_port: u16,
    pub local_port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTransport {
    pub alias: String,
    pub kind: String,
    pub resolved_target: String,
    pub forward: Option<ForwardRuntime>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RuntimeOwner {
    session_id: String,
    pid: u32,
    #[serde(default)]
    host_kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SharedForwardRuntime {
    key: String,
    upstream_target: String,
    remote_port: u16,
    local_port: u16,
    resolved_target: String,
    #[serde(default)]
    origin: RuntimeOrigin,
    owners: Vec<RuntimeOwner>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum RuntimeOrigin {
    #[serde(rename = "managed", alias = "created", alias = "reused", alias = "recovered")]
    Managed,
    #[serde(rename = "external")]
    External,
}

impl Default for RuntimeOrigin {
    fn default() -> Self {
        Self::Managed
    }
}

trait AdbOps {
    fn run_raw(&self, args: Vec<String>) -> Result<()>;
    fn run_stdout_raw(&self, args: Vec<String>) -> Result<String>;
    fn connect(&self, endpoint: &str) -> Result<()>;
    fn disconnect(&self, endpoint: &str) -> Result<()>;
}

impl AdbOps for Adb {
    fn run_raw(&self, args: Vec<String>) -> Result<()> {
        let _ = self.run(args)?;
        Ok(())
    }

    fn run_stdout_raw(&self, args: Vec<String>) -> Result<String> {
        self.run_stdout(args)
    }

    fn connect(&self, endpoint: &str) -> Result<()> {
        Adb::connect(self, endpoint)
    }

    fn disconnect(&self, endpoint: &str) -> Result<()> {
        Adb::disconnect(self, endpoint)
    }
}

pub fn resolve_alias_transport(
    config: &RadbConfig,
    alias: &str,
    adb: &Adb,
) -> Result<ResolvedTransport> {
    resolve_alias_transport_with_adb(config, alias, adb)
}

pub fn cleanup_runtime(adb: &Adb, transport: &ResolvedTransport) {
    cleanup_runtime_with_adb(adb, transport)
}

pub fn cleanup_from_env(adb: &Adb) {
    cleanup_from_env_with_adb(adb)
}

fn resolve_alias_transport_with_adb<A: AdbOps + ?Sized>(
    config: &RadbConfig,
    alias: &str,
    adb: &A,
) -> Result<ResolvedTransport> {
    let profile = config
        .profiles
        .get(alias)
        .with_context(|| format!("alias '{alias}' not found"))?;

    match profile {
        DeviceProfile::Usb { serial } => Ok(ResolvedTransport {
            alias: alias.to_string(),
            kind: "usb".to_string(),
            resolved_target: serial.clone(),
            forward: None,
        }),
        DeviceProfile::TcpDirect { host, port } => {
            let endpoint = format!("{host}:{port}");
            ensure_tcp_connected(adb, &endpoint)?;
            Ok(ResolvedTransport {
                alias: alias.to_string(),
                kind: "tcp-direct".to_string(),
                resolved_target: endpoint,
                forward: None,
            })
        }
        DeviceProfile::TcpForward { via, remote_port } => {
            let upstream_target = ensure_upstream_connected(adb, via)?;
            let key = forward_runtime_key(&upstream_target, *remote_port);
            let owner = current_runtime_owner();
            let runtime =
                acquire_shared_runtime(adb, &key, &upstream_target, *remote_port, &owner)?;

            Ok(ResolvedTransport {
                alias: alias.to_string(),
                kind: "tcp-forward".to_string(),
                resolved_target: runtime.resolved_target.clone(),
                forward: Some(ForwardRuntime {
                    key,
                    upstream_target,
                    remote_port: *remote_port,
                    local_port: runtime.local_port,
                }),
            })
        }
    }
}

fn acquire_shared_runtime<A: AdbOps + ?Sized>(
    adb: &A,
    key: &str,
    upstream_target: &str,
    remote_port: u16,
    owner: &RuntimeOwner,
) -> Result<SharedForwardRuntime> {
    let (runtime_path, lock_path) = runtime_paths(key)?;
    let _lock = acquire_runtime_lock(&lock_path)?;

    let existing = load_runtime_registry(&runtime_path)?;
    let mut existing_local_port = None;
    if let Some(mut runtime) = existing {
        existing_local_port = Some(runtime.local_port);
        prune_stale_owners(&mut runtime.owners);

        if runtime.upstream_target == upstream_target && runtime.remote_port == remote_port {
            match runtime_health(adb, &runtime)? {
                RuntimeHealth::Healthy => {
                    upsert_owner(&mut runtime.owners, owner);
                    save_runtime_registry(&runtime_path, &runtime)?;
                    return Ok(runtime);
                }
                RuntimeHealth::Offline => {
                    if recover_offline_runtime(adb, &runtime)? {
                        upsert_owner(&mut runtime.owners, owner);
                        save_runtime_registry(&runtime_path, &runtime)?;
                        return Ok(runtime);
                    }
                }
                RuntimeHealth::Unavailable => {}
            }
        }

        // Existing runtime entry is stale or unrecoverable; attempt best-effort cleanup
        // before rebuilding to avoid accumulating dead forwards.
        cleanup_runtime_entry(adb, &runtime);
    }

    if let Some(candidate) = select_external_candidate(
        adb,
        upstream_target,
        remote_port,
        existing_local_port,
    )? {
        match candidate.health {
            ExternalCandidateHealth::Healthy => {
                let mut owners = Vec::new();
                upsert_owner(&mut owners, owner);
                let runtime = SharedForwardRuntime {
                    key: key.to_string(),
                    upstream_target: upstream_target.to_string(),
                    remote_port,
                    local_port: candidate.local_port,
                    resolved_target: candidate.resolved_target,
                    origin: RuntimeOrigin::External,
                    owners,
                };
                save_runtime_registry(&runtime_path, &runtime)?;
                return Ok(runtime);
            }
            ExternalCandidateHealth::Offline => {
                let _ = adb.disconnect(&candidate.resolved_target);
            }
        }
    }

    let local_port = find_free_local_port()?;
    create_forward(adb, upstream_target, local_port, remote_port)?;

    let resolved_target = format!("127.0.0.1:{local_port}");
    adb.connect(&resolved_target)
        .with_context(|| format!("failed to connect forwarded target {resolved_target}"))?;

    let mut owners = Vec::new();
    upsert_owner(&mut owners, owner);
    let runtime = SharedForwardRuntime {
        key: key.to_string(),
        upstream_target: upstream_target.to_string(),
        remote_port,
        local_port,
        resolved_target,
        origin: RuntimeOrigin::Managed,
        owners,
    };
    save_runtime_registry(&runtime_path, &runtime)?;
    Ok(runtime)
}

fn cleanup_runtime_with_adb<A: AdbOps + ?Sized>(adb: &A, transport: &ResolvedTransport) {
    if let Some(forward) = &transport.forward {
        let owner = current_runtime_owner();
        release_shared_runtime(adb, &forward.key, &owner);
    }
}

fn cleanup_from_env_with_adb<A: AdbOps + ?Sized>(adb: &A) {
    if let (Some(runtime_key), Some(owner)) = (
        std::env::var(ENV_FORWARD_RUNTIME_KEY).ok(),
        current_runtime_owner_optional(),
    ) {
        release_shared_runtime(adb, runtime_key.trim(), &owner);
        return;
    }

    // Backward-compatible cleanup path for shells that predate runtime registry support.
    let local_port = std::env::var(ENV_FORWARD_LOCAL_PORT)
        .ok()
        .and_then(|raw| raw.parse::<u16>().ok());
    let _remote_port = std::env::var(ENV_FORWARD_REMOTE_PORT)
        .ok()
        .and_then(|raw| raw.parse::<u16>().ok());
    let upstream_target = std::env::var(ENV_FORWARD_UPSTREAM).ok();

    if let (Some(local_port), Some(upstream_target)) = (local_port, upstream_target) {
        let localhost_target = format!("127.0.0.1:{local_port}");
        let _ = adb.disconnect(&localhost_target);
        let args = vec![
            "-s".to_string(),
            upstream_target,
            "forward".to_string(),
            "--remove".to_string(),
            format!("tcp:{local_port}"),
        ];
        let _ = adb.run_raw(args);
    }
}

fn release_shared_runtime<A: AdbOps + ?Sized>(adb: &A, key: &str, owner: &RuntimeOwner) {
    let Ok((runtime_path, lock_path)) = runtime_paths(key) else {
        return;
    };
    if !runtime_path.exists() {
        return;
    }

    let Ok(_lock) = acquire_runtime_lock(&lock_path) else {
        return;
    };

    let Ok(Some(mut runtime)) = load_runtime_registry(&runtime_path) else {
        return;
    };

    prune_stale_owners(&mut runtime.owners);
    runtime.owners.retain(|existing| !same_owner(existing, owner));

    if !runtime.owners.is_empty() {
        let _ = save_runtime_registry(&runtime_path, &runtime);
        return;
    }

    cleanup_runtime_entry(adb, &runtime);
    let _ = fs::remove_file(&runtime_path);
}

fn cleanup_runtime_entry<A: AdbOps + ?Sized>(adb: &A, runtime: &SharedForwardRuntime) {
    if runtime.origin != RuntimeOrigin::Managed {
        return;
    }
    let _ = adb.disconnect(&runtime.resolved_target);
    let args = vec![
        "-s".to_string(),
        runtime.upstream_target.clone(),
        "forward".to_string(),
        "--remove".to_string(),
        format!("tcp:{}", runtime.local_port),
    ];
    let _ = adb.run_raw(args);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuntimeHealth {
    Healthy,
    Offline,
    Unavailable,
}

fn runtime_health<A: AdbOps + ?Sized>(
    adb: &A,
    runtime: &SharedForwardRuntime,
) -> Result<RuntimeHealth> {
    let devices = adb.run_stdout_raw(vec!["devices".to_string()])?;
    let device_state = parse_devices_output(&devices)
        .into_iter()
        .find(|device| device.target == runtime.resolved_target)
        .map(|device| device.state);

    let forwards = adb
        .run_stdout_raw(vec!["forward".to_string(), "--list".to_string()])
        .unwrap_or_default();
    let has_forward = parse_forward_output(&forwards).into_iter().any(|entry| {
        entry.upstream_target == runtime.upstream_target
            && entry.local_port == runtime.local_port
            && entry.remote_port == runtime.remote_port
    });

    if has_forward && device_state.as_deref() == Some("device") {
        return Ok(RuntimeHealth::Healthy);
    }
    if has_forward && device_state.as_deref() == Some("offline") {
        return Ok(RuntimeHealth::Offline);
    }
    Ok(RuntimeHealth::Unavailable)
}

fn recover_offline_runtime<A: AdbOps + ?Sized>(
    adb: &A,
    runtime: &SharedForwardRuntime,
) -> Result<bool> {
    let _ = adb.disconnect(&runtime.resolved_target);
    if adb.connect(&runtime.resolved_target).is_err() {
        return Ok(false);
    }
    Ok(matches!(
        runtime_health(adb, runtime)?,
        RuntimeHealth::Healthy
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExternalCandidateHealth {
    Healthy,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExternalCandidate {
    local_port: u16,
    resolved_target: String,
    health: ExternalCandidateHealth,
}

fn select_external_candidate<A: AdbOps + ?Sized>(
    adb: &A,
    upstream_target: &str,
    remote_port: u16,
    exclude_local_port: Option<u16>,
) -> Result<Option<ExternalCandidate>> {
    let devices = adb.run_stdout_raw(vec!["devices".to_string()])?;
    let device_states: HashMap<String, String> = parse_devices_output(&devices)
        .into_iter()
        .map(|device| (device.target, device.state))
        .collect();

    let forwards = adb
        .run_stdout_raw(vec!["forward".to_string(), "--list".to_string()])
        .unwrap_or_default();
    let mut healthy = Vec::new();
    let mut offline = Vec::new();

    for entry in parse_forward_output(&forwards).into_iter().filter(|entry| {
        entry.upstream_target == upstream_target && entry.remote_port == remote_port
    }) {
        if exclude_local_port == Some(entry.local_port) {
            continue;
        }
        let resolved_target = format!("127.0.0.1:{}", entry.local_port);
        match device_states.get(&resolved_target).map(String::as_str) {
            Some("device") => healthy.push(ExternalCandidate {
                local_port: entry.local_port,
                resolved_target,
                health: ExternalCandidateHealth::Healthy,
            }),
            Some("offline") => offline.push(ExternalCandidate {
                local_port: entry.local_port,
                resolved_target,
                health: ExternalCandidateHealth::Offline,
            }),
            _ => {}
        }
    }

    healthy.sort_by_key(|candidate| candidate.local_port);
    offline.sort_by_key(|candidate| candidate.local_port);

    if let Some(candidate) = healthy.into_iter().next() {
        return Ok(Some(candidate));
    }
    if let Some(candidate) = offline.into_iter().next() {
        return Ok(Some(candidate));
    }
    Ok(None)
}

fn upsert_owner(owners: &mut Vec<RuntimeOwner>, owner: &RuntimeOwner) {
    if owners.iter().any(|existing| same_owner(existing, owner)) {
        return;
    }
    owners.push(owner.clone());
}

fn same_owner(left: &RuntimeOwner, right: &RuntimeOwner) -> bool {
    left.session_id == right.session_id && left.pid == right.pid
}

fn prune_stale_owners(owners: &mut Vec<RuntimeOwner>) {
    owners.retain(|owner| process_is_alive(owner.pid));
}

fn process_is_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }

    #[cfg(unix)]
    {
        let output = std::process::Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "pid="])
            .output();

        return match output {
            Ok(result) if result.status.success() => {
                !String::from_utf8_lossy(&result.stdout).trim().is_empty()
            }
            // If probing fails, keep owner to avoid aggressive teardown on uncertain state.
            Ok(_) => false,
            Err(_) => true,
        };
    }

    #[cfg(windows)]
    {
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output();
        return match output {
            Ok(result) if result.status.success() => {
                let stdout = String::from_utf8_lossy(&result.stdout);
                let line = stdout.trim();
                !line.is_empty() && !line.starts_with("INFO:")
            }
            Ok(_) => false,
            Err(_) => true,
        };
    }

    #[cfg(not(any(unix, windows)))]
    {
        true
    }
}

fn current_runtime_owner() -> RuntimeOwner {
    current_runtime_owner_optional().unwrap_or_else(|| RuntimeOwner {
        session_id: format!("legacy-{}", std::process::id()),
        pid: std::process::id(),
        host_kind: detect_host_kind(),
    })
}

fn current_runtime_owner_optional() -> Option<RuntimeOwner> {
    let session_id = std::env::var(ENV_SESSION_ID).ok()?;
    let session_id = session_id.trim();
    if session_id.is_empty() {
        return None;
    }

    let pid = std::env::var(ENV_SHELL_PID)
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|value| *value > 0)
        .unwrap_or_else(std::process::id);

    let host_kind = std::env::var(ENV_HOST_KIND).unwrap_or_else(|_| detect_host_kind());

    Some(RuntimeOwner {
        session_id: session_id.to_string(),
        pid,
        host_kind,
    })
}

fn detect_host_kind() -> String {
    if cfg!(windows) {
        "windows-repl".to_string()
    } else {
        "unix-shim".to_string()
    }
}

fn forward_runtime_key(upstream_target: &str, remote_port: u16) -> String {
    let mut hasher = DefaultHasher::new();
    "tcp-forward".hash(&mut hasher);
    upstream_target.hash(&mut hasher);
    remote_port.hash(&mut hasher);
    let digest = hasher.finish();

    let mut upstream = sanitize_filename_component(upstream_target);
    if upstream.len() > 48 {
        upstream.truncate(48);
    }

    format!("tcp-forward-{upstream}-{remote_port}-{digest:016x}")
}

fn sanitize_filename_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    out.trim_matches('_').to_string()
}

fn runtime_paths(key: &str) -> Result<(PathBuf, PathBuf)> {
    let base = runtime_registry_dir()?;
    fs::create_dir_all(&base).with_context(|| {
        format!(
            "failed to create runtime registry directory {}",
            base.display()
        )
    })?;

    Ok((
        base.join(format!("{key}.toml")),
        base.join(format!("{key}.lock")),
    ))
}

fn runtime_registry_dir() -> Result<PathBuf> {
    if let Ok(override_dir) = std::env::var("RADB_RUNTIME_DIR") {
        let path = PathBuf::from(override_dir);
        if !path.as_os_str().is_empty() {
            return Ok(path);
        }
    }

    let base = dirs::data_dir().context("could not resolve user data directory")?;
    Ok(base.join("radb").join("runtime").join("forwards"))
}

fn load_runtime_registry(path: &Path) -> Result<Option<SharedForwardRuntime>> {
    if !path.exists() {
        return Ok(None);
    }

    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read runtime registry {}", path.display()))?;
    let runtime: SharedForwardRuntime = toml::from_str(&raw)
        .with_context(|| format!("failed to parse runtime registry {}", path.display()))?;
    Ok(Some(runtime))
}

fn save_runtime_registry(path: &Path, runtime: &SharedForwardRuntime) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create runtime registry directory {}",
                parent.display()
            )
        })?;
    }

    let raw = toml::to_string(runtime).context("failed to serialize runtime registry")?;
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    fs::write(&tmp, raw)
        .with_context(|| format!("failed to write temporary runtime file {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| {
        format!(
            "failed to replace runtime registry {} with {}",
            path.display(),
            tmp.display()
        )
    })?;
    Ok(())
}

struct RuntimeLock {
    path: PathBuf,
    _file: File,
}

impl Drop for RuntimeLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn acquire_runtime_lock(path: &Path) -> Result<RuntimeLock> {
    let deadline = Instant::now() + RUNTIME_LOCK_TIMEOUT;
    loop {
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(file) => {
                return Ok(RuntimeLock {
                    path: path.to_path_buf(),
                    _file: file,
                });
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                if Instant::now() >= deadline {
                    bail!("timed out waiting for runtime lock {}", path.display());
                }
                thread::sleep(RUNTIME_LOCK_RETRY);
            }
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("failed to create runtime lock {}", path.display()));
            }
        }
    }
}

fn ensure_upstream_connected<A: AdbOps + ?Sized>(adb: &A, via: &UpstreamRef) -> Result<String> {
    match via {
        UpstreamRef::Usb { serial } => Ok(serial.clone()),
        UpstreamRef::TcpDirect { host, port } => {
            let endpoint = format!("{host}:{port}");
            ensure_tcp_connected(adb, &endpoint)?;
            Ok(endpoint)
        }
    }
}

fn ensure_tcp_connected<A: AdbOps + ?Sized>(adb: &A, endpoint: &str) -> Result<()> {
    if !is_target_connected(adb, endpoint)? {
        adb.connect(endpoint)
            .with_context(|| format!("failed to connect tcp target {endpoint}"))?;
    }
    Ok(())
}

fn is_target_connected<A: AdbOps + ?Sized>(adb: &A, target: &str) -> Result<bool> {
    let devices = adb.run_stdout_raw(vec!["devices".to_string()])?;
    let parsed = parse_devices_output(&devices);
    Ok(parsed
        .iter()
        .any(|device| device.target == target && device.state == "device"))
}

fn find_free_local_port() -> Result<u16> {
    let listener =
        TcpListener::bind("127.0.0.1:0").context("failed to allocate an ephemeral local port")?;
    let port = listener
        .local_addr()
        .context("failed to read local socket address")?
        .port();
    if port == 0 {
        bail!("allocated ephemeral port is 0");
    }
    drop(listener);
    Ok(port)
}

fn create_forward<A: AdbOps + ?Sized>(
    adb: &A,
    upstream_target: &str,
    local_port: u16,
    remote_port: u16,
) -> Result<()> {
    let args = vec![
        "-s".to_string(),
        upstream_target.to_string(),
        "forward".to_string(),
        format!("tcp:{local_port}"),
        format!("tcp:{remote_port}"),
    ];
    adb.run_raw(args).with_context(|| {
        format!(
            "failed to create adb forward from tcp:{local_port} to tcp:{remote_port} via {upstream_target}"
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::path::Path;
    use std::sync::{Mutex, OnceLock};

    use super::*;

    struct FakeAdb {
        devices_outputs: RefCell<VecDeque<String>>,
        forward_outputs: RefCell<VecDeque<String>>,
        calls: RefCell<Vec<String>>,
        fail_connect_once: RefCell<Vec<String>>,
    }

    impl FakeAdb {
        fn new(devices_outputs: Vec<&str>, forward_outputs: Vec<&str>) -> Self {
            Self {
                devices_outputs: RefCell::new(
                    devices_outputs
                        .into_iter()
                        .map(ToString::to_string)
                        .collect::<VecDeque<_>>(),
                ),
                forward_outputs: RefCell::new(
                    forward_outputs
                        .into_iter()
                        .map(ToString::to_string)
                        .collect::<VecDeque<_>>(),
                ),
                calls: RefCell::new(Vec::new()),
                fail_connect_once: RefCell::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl AdbOps for FakeAdb {
        fn run_raw(&self, args: Vec<String>) -> Result<()> {
            self.calls
                .borrow_mut()
                .push(format!("run {}", args.join(" ")));
            Ok(())
        }

        fn run_stdout_raw(&self, args: Vec<String>) -> Result<String> {
            self.calls
                .borrow_mut()
                .push(format!("run_stdout {}", args.join(" ")));
            if args == vec!["devices".to_string()] {
                return Ok(self
                    .devices_outputs
                    .borrow_mut()
                    .pop_front()
                    .unwrap_or_default());
            }
            if args == vec!["forward".to_string(), "--list".to_string()] {
                return Ok(self
                    .forward_outputs
                    .borrow_mut()
                    .pop_front()
                    .unwrap_or_default());
            }
            bail!("unexpected run_stdout args: {}", args.join(" "))
        }

        fn connect(&self, endpoint: &str) -> Result<()> {
            self.calls.borrow_mut().push(format!("connect {endpoint}"));
            let mut fail_once = self.fail_connect_once.borrow_mut();
            if let Some(pos) = fail_once.iter().position(|item| item == endpoint) {
                fail_once.remove(pos);
                bail!("simulated connect failure");
            }
            Ok(())
        }

        fn disconnect(&self, endpoint: &str) -> Result<()> {
            self.calls
                .borrow_mut()
                .push(format!("disconnect {endpoint}"));
            Ok(())
        }
    }

    struct EnvGuard {
        key: &'static str,
        previous: Option<String>,
    }

    impl EnvGuard {
        fn set(key: &'static str, value: String) -> Self {
            let previous = std::env::var(key).ok();
            unsafe { std::env::set_var(key, value) };
            Self { key, previous }
        }

        fn unset(key: &'static str) -> Self {
            let previous = std::env::var(key).ok();
            unsafe { std::env::remove_var(key) };
            Self { key, previous }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            if let Some(previous) = &self.previous {
                unsafe { std::env::set_var(self.key, previous) };
            } else {
                unsafe { std::env::remove_var(self.key) };
            }
        }
    }

    fn test_config() -> RadbConfig {
        let mut config = RadbConfig::new("/usr/bin/adb".to_string());
        config.profiles.insert(
            "box_debug".to_string(),
            DeviceProfile::TcpForward {
                via: UpstreamRef::Usb {
                    serial: "R3CT30XXXX".to_string(),
                },
                remote_port: 5555,
            },
        );
        config
    }

    fn write_registry(path: &Path, runtime: &SharedForwardRuntime) {
        save_runtime_registry(path, runtime).expect("write registry");
    }

    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
            .lock()
            .expect("lock env mutex")
    }

    #[test]
    fn allocates_non_zero_local_port() {
        let port = find_free_local_port().expect("port");
        assert!(port > 0);
    }

    #[test]
    fn encodes_cleanup_transport_from_env_shape() {
        let transport = ResolvedTransport {
            alias: "test".to_string(),
            kind: "tcp-forward".to_string(),
            resolved_target: "127.0.0.1:6100".to_string(),
            forward: Some(ForwardRuntime {
                key: "key".to_string(),
                upstream_target: "R3CT30XXXX".to_string(),
                remote_port: 5555,
                local_port: 6100,
            }),
        };
        assert_eq!(transport.forward.expect("forward").local_port, 6100);
    }

    #[test]
    fn loads_legacy_origin_values_as_managed() {
        let temp = tempfile::tempdir().expect("temp");
        let runtime_path = temp.path().join("legacy.toml");
        let raw = r#"
key = "runtime-key"
upstream_target = "R3CT30XXXX"
remote_port = 5555
local_port = 6100
resolved_target = "127.0.0.1:6100"
origin = "created"
owners = []
"#;
        std::fs::write(&runtime_path, raw).expect("write runtime file");
        let runtime = load_runtime_registry(&runtime_path)
            .expect("load")
            .expect("runtime exists");
        assert_eq!(runtime.origin, RuntimeOrigin::Managed);
    }

    #[test]
    fn reuses_healthy_shared_runtime() {
        let _guard = env_lock();
        let temp = tempfile::tempdir().expect("temp");
        let _runtime_dir = EnvGuard::set("RADB_RUNTIME_DIR", temp.path().display().to_string());
        let _session = EnvGuard::set(ENV_SESSION_ID, "session-a".to_string());
        let _shell_pid = EnvGuard::set(ENV_SHELL_PID, std::process::id().to_string());

        let key = forward_runtime_key("R3CT30XXXX", 5555);
        let (runtime_path, _) = runtime_paths(&key).expect("paths");
        write_registry(
            &runtime_path,
            &SharedForwardRuntime {
                key: key.clone(),
                upstream_target: "R3CT30XXXX".to_string(),
                remote_port: 5555,
                local_port: 6100,
                resolved_target: "127.0.0.1:6100".to_string(),
                origin: RuntimeOrigin::Managed,
                owners: vec![],
            },
        );

        let adb = FakeAdb::new(
            vec!["List of devices attached\n127.0.0.1:6100\tdevice\n"],
            vec!["R3CT30XXXX tcp:6100 tcp:5555\n"],
        );
        let config = test_config();

        let transport =
            resolve_alias_transport_with_adb(&config, "box_debug", &adb).expect("resolve");

        assert_eq!(transport.resolved_target, "127.0.0.1:6100");
        let calls = adb.calls();
        assert!(calls.iter().all(|call| !call.contains("forward tcp:")));

        let updated = load_runtime_registry(&runtime_path)
            .expect("load")
            .expect("runtime exists");
        assert_eq!(updated.owners.len(), 1);
        assert_eq!(updated.owners[0].session_id, "session-a");
    }

    #[test]
    fn recovers_offline_runtime_before_rebuild() {
        let _guard = env_lock();
        let temp = tempfile::tempdir().expect("temp");
        let _runtime_dir = EnvGuard::set("RADB_RUNTIME_DIR", temp.path().display().to_string());
        let _session = EnvGuard::set(ENV_SESSION_ID, "session-b".to_string());
        let _shell_pid = EnvGuard::set(ENV_SHELL_PID, std::process::id().to_string());

        let key = forward_runtime_key("R3CT30XXXX", 5555);
        let (runtime_path, _) = runtime_paths(&key).expect("paths");
        write_registry(
            &runtime_path,
            &SharedForwardRuntime {
                key,
                upstream_target: "R3CT30XXXX".to_string(),
                remote_port: 5555,
                local_port: 6100,
                resolved_target: "127.0.0.1:6100".to_string(),
                origin: RuntimeOrigin::Managed,
                owners: vec![],
            },
        );

        let adb = FakeAdb::new(
            vec![
                "List of devices attached\n127.0.0.1:6100\toffline\n",
                "List of devices attached\n127.0.0.1:6100\tdevice\n",
            ],
            vec![
                "R3CT30XXXX tcp:6100 tcp:5555\n",
                "R3CT30XXXX tcp:6100 tcp:5555\n",
            ],
        );

        let config = test_config();
        let transport =
            resolve_alias_transport_with_adb(&config, "box_debug", &adb).expect("resolve");
        assert_eq!(transport.resolved_target, "127.0.0.1:6100");

        let calls = adb.calls();
        let disconnect_idx = calls
            .iter()
            .position(|call| call == "disconnect 127.0.0.1:6100")
            .expect("disconnect called");
        let connect_idx = calls
            .iter()
            .position(|call| call == "connect 127.0.0.1:6100")
            .expect("connect called");
        assert!(disconnect_idx < connect_idx);
        assert!(
            calls
                .iter()
                .all(|call| !call.contains("run -s R3CT30XXXX forward tcp:"))
        );
    }

    #[test]
    fn adopts_external_healthy_runtime_when_registry_missing() {
        let _guard = env_lock();
        let temp = tempfile::tempdir().expect("temp");
        let _runtime_dir = EnvGuard::set("RADB_RUNTIME_DIR", temp.path().display().to_string());
        let _session = EnvGuard::set(ENV_SESSION_ID, "session-ext".to_string());
        let _shell_pid = EnvGuard::set(ENV_SHELL_PID, std::process::id().to_string());

        let adb = FakeAdb::new(
            vec!["List of devices attached\n127.0.0.1:6100\tdevice\n"],
            vec!["R3CT30XXXX tcp:6100 tcp:5555\n"],
        );
        let config = test_config();

        let transport =
            resolve_alias_transport_with_adb(&config, "box_debug", &adb).expect("resolve");
        assert_eq!(transport.resolved_target, "127.0.0.1:6100");

        let calls = adb.calls();
        assert!(calls.iter().all(|call| !call.contains("forward tcp:")));
        assert!(calls.iter().all(|call| !call.starts_with("connect 127.0.0.1:")));

        let key = forward_runtime_key("R3CT30XXXX", 5555);
        let (runtime_path, _) = runtime_paths(&key).expect("paths");
        let runtime = load_runtime_registry(&runtime_path)
            .expect("load")
            .expect("runtime exists");
        assert_eq!(runtime.origin, RuntimeOrigin::External);
        assert_eq!(runtime.resolved_target, "127.0.0.1:6100");
        assert_eq!(runtime.owners.len(), 1);
        assert_eq!(runtime.owners[0].session_id, "session-ext");
    }

    #[test]
    fn disconnects_external_offline_then_builds_managed_runtime() {
        let _guard = env_lock();
        let temp = tempfile::tempdir().expect("temp");
        let _runtime_dir = EnvGuard::set("RADB_RUNTIME_DIR", temp.path().display().to_string());
        let _session = EnvGuard::set(ENV_SESSION_ID, "session-offline".to_string());
        let _shell_pid = EnvGuard::set(ENV_SHELL_PID, std::process::id().to_string());

        let adb = FakeAdb::new(
            vec!["List of devices attached\n127.0.0.1:6100\toffline\n"],
            vec!["R3CT30XXXX tcp:6100 tcp:5555\n"],
        );
        let config = test_config();

        let transport =
            resolve_alias_transport_with_adb(&config, "box_debug", &adb).expect("resolve");
        assert!(transport.resolved_target.starts_with("127.0.0.1:"));

        let calls = adb.calls();
        let disconnect_idx = calls
            .iter()
            .position(|call| call == "disconnect 127.0.0.1:6100")
            .expect("disconnect called");
        let forward_idx = calls
            .iter()
            .position(|call| call.contains("run -s R3CT30XXXX forward tcp:"))
            .expect("forward created");
        assert!(disconnect_idx < forward_idx);

        let key = forward_runtime_key("R3CT30XXXX", 5555);
        let (runtime_path, _) = runtime_paths(&key).expect("paths");
        let runtime = load_runtime_registry(&runtime_path)
            .expect("load")
            .expect("runtime exists");
        assert_eq!(runtime.origin, RuntimeOrigin::Managed);
    }

    #[test]
    fn cleanup_only_tears_down_on_last_owner() {
        let _guard = env_lock();
        let temp = tempfile::tempdir().expect("temp");
        let _runtime_dir = EnvGuard::set("RADB_RUNTIME_DIR", temp.path().display().to_string());
        let _runtime_key_guard = EnvGuard::set(ENV_FORWARD_RUNTIME_KEY, "runtime-key".to_string());
        let _session = EnvGuard::set(ENV_SESSION_ID, "session-c".to_string());
        let _shell_pid = EnvGuard::set(ENV_SHELL_PID, std::process::id().to_string());
        let _legacy_local = EnvGuard::unset(ENV_FORWARD_LOCAL_PORT);
        let _legacy_upstream = EnvGuard::unset(ENV_FORWARD_UPSTREAM);
        let _legacy_remote = EnvGuard::unset(ENV_FORWARD_REMOTE_PORT);

        let (runtime_path, _) = runtime_paths("runtime-key").expect("paths");
        write_registry(
            &runtime_path,
            &SharedForwardRuntime {
                key: "runtime-key".to_string(),
                upstream_target: "R3CT30XXXX".to_string(),
                remote_port: 5555,
                local_port: 6100,
                resolved_target: "127.0.0.1:6100".to_string(),
                origin: RuntimeOrigin::Managed,
                owners: vec![
                    RuntimeOwner {
                        session_id: "session-c".to_string(),
                        pid: std::process::id(),
                        host_kind: "unix-shim".to_string(),
                    },
                    RuntimeOwner {
                        session_id: "session-other".to_string(),
                        pid: std::process::id(),
                        host_kind: "unix-shim".to_string(),
                    },
                ],
            },
        );

        let adb = FakeAdb::new(vec![], vec![]);
        cleanup_from_env_with_adb(&adb);

        let calls = adb.calls();
        assert!(
            calls
                .iter()
                .all(|call| !call.contains("disconnect 127.0.0.1:6100"))
        );
        assert!(calls.iter().all(|call| !call.contains("forward --remove")));

        let updated = load_runtime_registry(&runtime_path)
            .expect("load")
            .expect("runtime exists");
        assert_eq!(updated.owners.len(), 1);
        assert_eq!(updated.owners[0].session_id, "session-other");
    }

    #[test]
    fn cleanup_prunes_stale_owner_and_tears_down_last_runtime() {
        let _guard = env_lock();
        let temp = tempfile::tempdir().expect("temp");
        let _runtime_dir = EnvGuard::set("RADB_RUNTIME_DIR", temp.path().display().to_string());
        let _runtime_key_guard =
            EnvGuard::set(ENV_FORWARD_RUNTIME_KEY, "runtime-key-2".to_string());
        let _session = EnvGuard::set(ENV_SESSION_ID, "session-d".to_string());
        let _shell_pid = EnvGuard::set(ENV_SHELL_PID, std::process::id().to_string());

        let (runtime_path, _) = runtime_paths("runtime-key-2").expect("paths");
        write_registry(
            &runtime_path,
            &SharedForwardRuntime {
                key: "runtime-key-2".to_string(),
                upstream_target: "R3CT30XXXX".to_string(),
                remote_port: 5555,
                local_port: 6200,
                resolved_target: "127.0.0.1:6200".to_string(),
                origin: RuntimeOrigin::Managed,
                owners: vec![
                    RuntimeOwner {
                        session_id: "session-d".to_string(),
                        pid: std::process::id(),
                        host_kind: "unix-shim".to_string(),
                    },
                    RuntimeOwner {
                        session_id: "stale".to_string(),
                        pid: 0,
                        host_kind: "unix-shim".to_string(),
                    },
                ],
            },
        );

        let adb = FakeAdb::new(vec![], vec![]);
        cleanup_from_env_with_adb(&adb);

        let calls = adb.calls();
        assert!(calls.iter().any(|call| call == "disconnect 127.0.0.1:6200"));
        assert!(
            calls
                .iter()
                .any(|call| call == "run -s R3CT30XXXX forward --remove tcp:6200")
        );
        assert!(!runtime_path.exists());
    }

    #[test]
    fn cleanup_external_runtime_does_not_tear_down_forward() {
        let _guard = env_lock();
        let temp = tempfile::tempdir().expect("temp");
        let _runtime_dir = EnvGuard::set("RADB_RUNTIME_DIR", temp.path().display().to_string());
        let _runtime_key_guard =
            EnvGuard::set(ENV_FORWARD_RUNTIME_KEY, "runtime-key-external".to_string());
        let _session = EnvGuard::set(ENV_SESSION_ID, "session-external".to_string());
        let _shell_pid = EnvGuard::set(ENV_SHELL_PID, std::process::id().to_string());

        let (runtime_path, _) = runtime_paths("runtime-key-external").expect("paths");
        write_registry(
            &runtime_path,
            &SharedForwardRuntime {
                key: "runtime-key-external".to_string(),
                upstream_target: "R3CT30XXXX".to_string(),
                remote_port: 5555,
                local_port: 6201,
                resolved_target: "127.0.0.1:6201".to_string(),
                origin: RuntimeOrigin::External,
                owners: vec![RuntimeOwner {
                    session_id: "session-external".to_string(),
                    pid: std::process::id(),
                    host_kind: "unix-shim".to_string(),
                }],
            },
        );

        let adb = FakeAdb::new(vec![], vec![]);
        cleanup_from_env_with_adb(&adb);

        let calls = adb.calls();
        assert!(calls.iter().all(|call| !call.starts_with("disconnect 127.0.0.1:")));
        assert!(calls.iter().all(|call| !call.contains("forward --remove")));
        assert!(!runtime_path.exists());
    }
}
