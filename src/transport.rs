use std::net::TcpListener;

use anyhow::{Context, Result, bail};

use crate::adb::Adb;
use crate::config::{DeviceProfile, RadbConfig, UpstreamRef};
use crate::discovery::parse_devices_output;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardRuntime {
    pub upstream_target: String,
    pub local_port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTransport {
    pub alias: String,
    pub kind: String,
    pub resolved_target: String,
    pub forward: Option<ForwardRuntime>,
}

pub fn resolve_alias_transport(
    config: &RadbConfig,
    alias: &str,
    adb: &Adb,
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
            let local_port = find_free_local_port()?;
            create_forward(adb, &upstream_target, local_port, *remote_port)?;

            let localhost_target = format!("127.0.0.1:{local_port}");
            adb.connect(&localhost_target).with_context(|| {
                format!("failed to connect forwarded target {localhost_target}")
            })?;

            Ok(ResolvedTransport {
                alias: alias.to_string(),
                kind: "tcp-forward".to_string(),
                resolved_target: localhost_target,
                forward: Some(ForwardRuntime {
                    upstream_target,
                    local_port,
                }),
            })
        }
    }
}

pub fn cleanup_runtime(adb: &Adb, transport: &ResolvedTransport) {
    if let Some(forward) = &transport.forward {
        let localhost_target = format!("127.0.0.1:{}", forward.local_port);
        let _ = adb.disconnect(&localhost_target);

        let args = vec![
            "-s".to_string(),
            forward.upstream_target.clone(),
            "forward".to_string(),
            "--remove".to_string(),
            format!("tcp:{}", forward.local_port),
        ];
        let _ = adb.run(args);
    }
}

pub fn cleanup_from_env(adb: &Adb) {
    let local_port = std::env::var("RADB_FORWARD_LOCAL_PORT")
        .ok()
        .and_then(|raw| raw.parse::<u16>().ok());
    let upstream_target = std::env::var("RADB_FORWARD_UPSTREAM").ok();

    if let (Some(local_port), Some(upstream_target)) = (local_port, upstream_target) {
        let transport = ResolvedTransport {
            alias: std::env::var("RADB_ACTIVE_ALIAS").unwrap_or_default(),
            kind: "tcp-forward".to_string(),
            resolved_target: format!("127.0.0.1:{local_port}"),
            forward: Some(ForwardRuntime {
                upstream_target,
                local_port,
            }),
        };
        cleanup_runtime(adb, &transport);
    }
}

fn ensure_upstream_connected(adb: &Adb, via: &UpstreamRef) -> Result<String> {
    match via {
        UpstreamRef::Usb { serial } => Ok(serial.clone()),
        UpstreamRef::TcpDirect { host, port } => {
            let endpoint = format!("{host}:{port}");
            ensure_tcp_connected(adb, &endpoint)?;
            Ok(endpoint)
        }
    }
}

fn ensure_tcp_connected(adb: &Adb, endpoint: &str) -> Result<()> {
    if !is_target_connected(adb, endpoint)? {
        adb.connect(endpoint)
            .with_context(|| format!("failed to connect tcp target {endpoint}"))?;
    }
    Ok(())
}

fn is_target_connected(adb: &Adb, target: &str) -> Result<bool> {
    let devices = adb.run_stdout(["devices"])?;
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

fn create_forward(
    adb: &Adb,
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
    adb.run(args).with_context(|| {
        format!(
            "failed to create adb forward from tcp:{local_port} to tcp:{remote_port} via {upstream_target}"
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
                upstream_target: "R3CT30XXXX".to_string(),
                local_port: 6100,
            }),
        };
        assert_eq!(transport.forward.expect("forward").local_port, 6100);
    }
}
