use std::time::{SystemTime, UNIX_EPOCH};
use std::path::Path;

use anyhow::Result;

use crate::adb::Adb;
use crate::adb_exec::{ExecIoMode, ExecOutcome, run_alias_bound_adb, run_plain_adb};
use crate::config::RadbConfig;
use crate::shell::completion_items;
use crate::transport::{ResolvedTransport, cleanup_runtime, resolve_alias_transport};

const ENV_ACTIVE_ALIAS: &str = "RADB_ACTIVE_ALIAS";
const ENV_ACTIVE_TARGET: &str = "RADB_ACTIVE_TARGET";
const ENV_ACTIVE_KIND: &str = "RADB_ACTIVE_KIND";
const ENV_REAL_ADB: &str = "RADB_REAL_ADB";
const ENV_SESSION_ID: &str = "RADB_SESSION_ID";
const ENV_SHELL_PID: &str = "RADB_SHELL_PID";
const ENV_HOST_KIND: &str = "RADB_HOST_KIND";
const ENV_FORWARD_RUNTIME_KEY: &str = "RADB_FORWARD_RUNTIME_KEY";
const ENV_FORWARD_LOCAL_PORT: &str = "RADB_FORWARD_LOCAL_PORT";
const ENV_FORWARD_REMOTE_PORT: &str = "RADB_FORWARD_REMOTE_PORT";
const ENV_FORWARD_UPSTREAM: &str = "RADB_FORWARD_UPSTREAM";

#[derive(Debug)]
pub struct InteractiveSession {
    config: RadbConfig,
    adb: Adb,
    active: Option<ResolvedTransport>,
}

impl InteractiveSession {
    pub fn create(config: RadbConfig, host_kind: &str, initial_alias: Option<&str>) -> Result<Self> {
        let adb = Adb::new(&config.adb_path);
        ensure_session_env(host_kind);
        set_env(ENV_REAL_ADB, &config.adb_path);

        let mut session = Self {
            config,
            adb,
            active: None,
        };

        if let Some(alias) = initial_alias {
            session.activate_alias(alias)?;
        } else {
            session.clear_active_env();
        }

        Ok(session)
    }

    pub fn config(&self) -> &RadbConfig {
        &self.config
    }

    pub fn adb_path(&self) -> &Path {
        self.adb.path()
    }

    pub fn active_alias(&self) -> Option<&str> {
        self.active.as_ref().map(|transport| transport.alias.as_str())
    }

    pub fn active_target(&self) -> Option<&str> {
        self.active
            .as_ref()
            .map(|transport| transport.resolved_target.as_str())
    }

    pub fn prompt_prefix(&self) -> String {
        if let Some(active_alias) = self.active_alias() {
            return format!("(radb:{active_alias})");
        }
        "(radb)".to_string()
    }

    pub fn activate_alias(&mut self, alias: &str) -> Result<()> {
        self.clear_current_runtime();
        let transport = resolve_alias_transport(&self.config, alias, &self.adb)?;
        self.set_active_env(&transport);
        self.active = Some(transport);
        Ok(())
    }

    pub fn clear_context(&mut self) {
        self.clear_current_runtime();
        self.clear_active_env();
    }

    pub fn completion_items(&self, with_status: bool) -> Result<Vec<String>> {
        completion_items(&self.config, &self.adb, with_status)
    }

    pub fn run_adb_command(&self, args: &[String], mode: ExecIoMode) -> Result<ExecOutcome> {
        if let Some(active) = &self.active {
            return run_alias_bound_adb(
                self.adb.path(),
                args,
                &active.resolved_target,
                mode,
            );
        }
        run_plain_adb(self.adb.path(), args, mode)
    }

    pub fn run_alias_command_once(
        &self,
        alias: &str,
        args: &[String],
        mode: ExecIoMode,
    ) -> Result<ExecOutcome> {
        if args.is_empty() {
            let stderr = format!(
                "usage: {alias} <adb-args...>\nhint: run `radb {alias}` to enter an interactive alias shell\n"
            );
            return Ok(ExecOutcome {
                status: 1,
                stdout: Vec::new(),
                stderr: stderr.into_bytes(),
            });
        }

        let transport = resolve_alias_transport(&self.config, alias, &self.adb)?;
        let result = run_alias_bound_adb(self.adb.path(), args, &transport.resolved_target, mode);
        cleanup_runtime(&self.adb, &transport);
        result
    }

    fn clear_current_runtime(&mut self) {
        if let Some(current) = self.active.take() {
            cleanup_runtime(&self.adb, &current);
        }
    }

    fn set_active_env(&self, transport: &ResolvedTransport) {
        set_env(ENV_ACTIVE_ALIAS, &transport.alias);
        set_env(ENV_ACTIVE_TARGET, &transport.resolved_target);
        set_env(ENV_ACTIVE_KIND, &transport.kind);
        clear_forward_env();
        if let Some(forward) = &transport.forward {
            set_env(ENV_FORWARD_RUNTIME_KEY, &forward.key);
            set_env(ENV_FORWARD_LOCAL_PORT, &forward.local_port.to_string());
            set_env(ENV_FORWARD_REMOTE_PORT, &forward.remote_port.to_string());
            set_env(ENV_FORWARD_UPSTREAM, &forward.upstream_target);
        }
    }

    fn clear_active_env(&self) {
        remove_env(ENV_ACTIVE_ALIAS);
        remove_env(ENV_ACTIVE_TARGET);
        remove_env(ENV_ACTIVE_KIND);
        clear_forward_env();
    }
}

impl Drop for InteractiveSession {
    fn drop(&mut self) {
        self.clear_context();
    }
}

fn clear_forward_env() {
    remove_env(ENV_FORWARD_RUNTIME_KEY);
    remove_env(ENV_FORWARD_LOCAL_PORT);
    remove_env(ENV_FORWARD_REMOTE_PORT);
    remove_env(ENV_FORWARD_UPSTREAM);
}

fn ensure_session_env(host_kind: &str) {
    set_env(ENV_HOST_KIND, host_kind);
    set_env(ENV_SHELL_PID, &std::process::id().to_string());

    let session_id = std::env::var(ENV_SESSION_ID)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(generate_session_id);
    set_env(ENV_SESSION_ID, &session_id);
}

pub fn generate_session_id() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let nonce: u64 = rand::random();
    format!("radb-{now:x}-{nonce:016x}")
}

fn set_env(key: &str, value: &str) {
    // SAFETY: `radb` controls all mutations to these process-scoped env vars.
    unsafe { std::env::set_var(key, value) };
}

fn remove_env(key: &str) {
    // SAFETY: `radb` controls all mutations to these process-scoped env vars.
    unsafe { std::env::remove_var(key) };
}
