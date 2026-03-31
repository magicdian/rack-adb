use std::collections::HashMap;

use anyhow::Result;
use regex::Regex;

use crate::adb::Adb;
use crate::config::{
    DeviceProfile, RadbConfig, UpstreamRef, find_alias_command_conflict, validate_alias,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbDevice {
    pub target: String,
    pub state: String,
    pub details: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardEntry {
    pub upstream_target: String,
    pub local_port: u16,
    pub remote_port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredProfile {
    pub alias: String,
    pub profile: DeviceProfile,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    Created { alias: String },
    Updated { alias: String },
    Unchanged { alias: String },
}

pub fn discover_live_profiles(adb: &Adb) -> Result<Vec<DiscoveredProfile>> {
    let devices_raw = adb.run_stdout(["devices", "-l"])?;
    let forward_raw = adb
        .run_stdout(["forward", "--list"])
        .unwrap_or_else(|_| String::new());

    let devices = parse_devices_output(&devices_raw);
    let forwards = parse_forward_output(&forward_raw);
    Ok(build_discovered_profiles(&devices, &forwards))
}

pub fn parse_devices_output(raw: &str) -> Vec<AdbDevice> {
    raw.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("List of devices attached") {
                return None;
            }
            let mut parts = trimmed.split_whitespace();
            let target = parts.next()?.to_string();
            let state = parts.next().unwrap_or("unknown").to_string();
            let details = parts.collect::<Vec<_>>().join(" ");
            Some(AdbDevice {
                target,
                state,
                details,
            })
        })
        .collect()
}

pub fn parse_forward_output(raw: &str) -> Vec<ForwardEntry> {
    let Ok(pattern) = Regex::new(r"^(?P<upstream>\S+)\s+tcp:(?P<local>\d+)\s+tcp:(?P<remote>\d+)$")
    else {
        return Vec::new();
    };

    raw.lines()
        .filter_map(|line| {
            let caps = pattern.captures(line.trim())?;
            let upstream_target = caps.name("upstream")?.as_str().to_string();
            let local_port = caps.name("local")?.as_str().parse::<u16>().ok()?;
            let remote_port = caps.name("remote")?.as_str().parse::<u16>().ok()?;
            Some(ForwardEntry {
                upstream_target,
                local_port,
                remote_port,
            })
        })
        .collect()
}

pub fn build_discovered_profiles(
    devices: &[AdbDevice],
    forwards: &[ForwardEntry],
) -> Vec<DiscoveredProfile> {
    let forward_map: HashMap<u16, &ForwardEntry> = forwards
        .iter()
        .map(|entry| (entry.local_port, entry))
        .collect();
    let mut result = Vec::new();

    for device in devices {
        if device.state != "device" {
            continue;
        }

        if let Some(port) = parse_localhost_port(&device.target) {
            if let Some(forward) = forward_map.get(&port) {
                let via = parse_upstream_ref(&forward.upstream_target);
                result.push(DiscoveredProfile {
                    alias: derive_alias(
                        "fwd",
                        &format!("{}-{}", forward.upstream_target, forward.remote_port),
                    ),
                    profile: DeviceProfile::TcpForward {
                        via,
                        remote_port: forward.remote_port,
                    },
                    status: "online".to_string(),
                });
                continue;
            }
        }

        if is_tcp_target(&device.target) {
            if is_localhost_target(&device.target) {
                continue;
            }
            let (host, port) = split_host_port(&device.target);
            result.push(DiscoveredProfile {
                alias: derive_alias("tcp", &device.target),
                profile: DeviceProfile::TcpDirect { host, port },
                status: "online".to_string(),
            });
            continue;
        }

        result.push(DiscoveredProfile {
            alias: derive_alias("usb", &device.target),
            profile: DeviceProfile::Usb {
                serial: device.target.clone(),
            },
            status: "online".to_string(),
        });
    }

    result
}

pub fn import_profiles(
    config: &mut RadbConfig,
    entries: &[DiscoveredProfile],
) -> (usize, usize, usize) {
    let mut created = 0usize;
    let mut updated = 0usize;
    let mut unchanged = 0usize;
    for entry in entries {
        if let Ok(outcome) = import_single_profile(config, entry) {
            match outcome {
                ImportOutcome::Created { .. } => created += 1,
                ImportOutcome::Updated { .. } => updated += 1,
                ImportOutcome::Unchanged { .. } => unchanged += 1,
            }
        }
    }
    (created, updated, unchanged)
}

pub fn import_single_profile(
    config: &mut RadbConfig,
    entry: &DiscoveredProfile,
) -> Result<ImportOutcome> {
    validate_alias(&entry.alias)?;

    if let Some(existing_alias) = config
        .profiles
        .iter()
        .find(|(_, profile)| *profile == &entry.profile)
        .map(|(alias, _)| alias.clone())
    {
        return Ok(ImportOutcome::Unchanged {
            alias: existing_alias,
        });
    }

    if let Some(existing_profile) = config.profiles.get_mut(&entry.alias) {
        *existing_profile = entry.profile.clone();
        return Ok(ImportOutcome::Updated {
            alias: entry.alias.clone(),
        });
    }

    let alias = ensure_unique_alias(config, &entry.alias);
    validate_alias(&alias)?;
    config.profiles.insert(alias.clone(), entry.profile.clone());
    Ok(ImportOutcome::Created { alias })
}

pub fn ensure_unique_alias(config: &RadbConfig, base: &str) -> String {
    if !config.profiles.contains_key(base)
        && find_alias_command_conflict(
            config.profiles.keys().map(|value| value.as_str()),
            base,
            None,
        )
        .is_none()
    {
        return base.to_string();
    }
    for i in 1.. {
        let candidate = format!("{base}_{i}");
        if !config.profiles.contains_key(&candidate)
            && find_alias_command_conflict(
                config.profiles.keys().map(|value| value.as_str()),
                &candidate,
                None,
            )
            .is_none()
        {
            return candidate;
        }
    }
    base.to_string()
}

fn parse_upstream_ref(raw: &str) -> UpstreamRef {
    if is_tcp_target(raw) {
        let (host, port) = split_host_port(raw);
        UpstreamRef::TcpDirect { host, port }
    } else {
        UpstreamRef::Usb {
            serial: raw.to_string(),
        }
    }
}

fn split_host_port(raw: &str) -> (String, u16) {
    let mut parts = raw.splitn(2, ':');
    let host = parts.next().unwrap_or_default().to_string();
    let port = parts
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(5555);
    (host, port)
}

fn parse_localhost_port(raw: &str) -> Option<u16> {
    if !is_localhost_target(raw) {
        return None;
    }
    raw.split(':').nth(1)?.parse::<u16>().ok()
}

fn is_localhost_target(raw: &str) -> bool {
    raw.starts_with("127.0.0.1:")
}

fn is_tcp_target(raw: &str) -> bool {
    raw.contains(':')
}

fn derive_alias(prefix: &str, raw: &str) -> String {
    let suffix: String = raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("{prefix}_{suffix}")
        .trim_matches('_')
        .to_string()
        .replace("__", "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_devices_output() {
        let raw = r#"List of devices attached
R3CT30XXXX	device product:foo model:bar
192.168.10.23:5555	device product:baz
127.0.0.1:6100	device
"#;

        let devices = parse_devices_output(raw);
        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0].target, "R3CT30XXXX");
        assert_eq!(devices[1].target, "192.168.10.23:5555");
    }

    #[test]
    fn parses_forward_output() {
        let raw = "R3CT30XXXX tcp:6100 tcp:5555\n";
        let forwards = parse_forward_output(raw);
        assert_eq!(forwards.len(), 1);
        assert_eq!(forwards[0].local_port, 6100);
        assert_eq!(forwards[0].remote_port, 5555);
    }

    #[test]
    fn builds_forward_profile_from_localhost_device() {
        let devices = vec![AdbDevice {
            target: "127.0.0.1:6100".to_string(),
            state: "device".to_string(),
            details: String::new(),
        }];
        let forwards = vec![ForwardEntry {
            upstream_target: "R3CT30XXXX".to_string(),
            local_port: 6100,
            remote_port: 5555,
        }];

        let profiles = build_discovered_profiles(&devices, &forwards);
        assert_eq!(profiles.len(), 1);
        assert!(matches!(
            profiles[0].profile,
            DeviceProfile::TcpForward { .. }
        ));
    }

    #[test]
    fn importing_same_discovery_target_is_idempotent() {
        let mut config = RadbConfig::new("/usr/bin/adb".to_string());
        let entry = DiscoveredProfile {
            alias: "usb_r3ct30xxxx".to_string(),
            profile: DeviceProfile::Usb {
                serial: "R3CT30XXXX".to_string(),
            },
            status: "online".to_string(),
        };

        let first = import_single_profile(&mut config, &entry).expect("first import");
        let second = import_single_profile(&mut config, &entry).expect("second import");

        assert!(matches!(first, ImportOutcome::Created { .. }));
        assert!(matches!(second, ImportOutcome::Unchanged { .. }));
        assert_eq!(config.profiles.len(), 1);
    }

    #[test]
    fn importing_updates_when_alias_exists_with_different_profile() {
        let mut config = RadbConfig::new("/usr/bin/adb".to_string());
        config.profiles.insert(
            "tcp_lab".to_string(),
            DeviceProfile::TcpDirect {
                host: "192.168.10.23".to_string(),
                port: 5555,
            },
        );
        let entry = DiscoveredProfile {
            alias: "tcp_lab".to_string(),
            profile: DeviceProfile::TcpDirect {
                host: "192.168.10.23".to_string(),
                port: 5566,
            },
            status: "online".to_string(),
        };

        let outcome = import_single_profile(&mut config, &entry).expect("import");
        assert!(matches!(outcome, ImportOutcome::Updated { .. }));
        assert!(matches!(
            config.profiles.get("tcp_lab"),
            Some(DeviceProfile::TcpDirect { port: 5566, .. })
        ));
    }

    #[test]
    fn ensure_unique_alias_avoids_case_insensitive_command_collision() {
        let mut config = RadbConfig::new("/usr/bin/adb".to_string());
        config.profiles.insert(
            "box_debug".to_string(),
            DeviceProfile::Usb {
                serial: "R3CT30XXXX".to_string(),
            },
        );

        let alias = ensure_unique_alias(&config, "Box_Debug");
        assert_eq!(alias, "Box_Debug_1");
    }
}
