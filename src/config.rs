use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub const CONFIG_FILE_NAME: &str = "radb.toml";
pub const SUPPORTED_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RadbConfig {
    pub version: u32,
    pub adb_path: String,
    #[serde(default)]
    pub default_shell: Option<String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, DeviceProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum DeviceProfile {
    Usb { serial: String },
    TcpDirect { host: String, port: u16 },
    TcpForward { via: UpstreamRef, remote_port: u16 },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum UpstreamRef {
    Usb { serial: String },
    TcpDirect { host: String, port: u16 },
}

impl RadbConfig {
    pub fn new(adb_path: String) -> Self {
        Self {
            version: SUPPORTED_VERSION,
            adb_path,
            default_shell: None,
            profiles: BTreeMap::new(),
        }
    }

    pub fn load() -> Result<Self> {
        let path = config_file_path()?;
        if !path.exists() {
            bail!("配置文件不存在，请先运行 `radb setup`");
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("failed to read config file at {}", path.display()))?;
        let config: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse config file at {}", path.display()))?;
        config.validate()?;
        Ok(config)
    }

    pub fn load_optional() -> Result<Option<Self>> {
        let path = config_file_path()?;
        if !path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("failed to read config file at {}", path.display()))?;
        let config: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse config file at {}", path.display()))?;
        config.validate()?;
        Ok(Some(config))
    }

    pub fn save(&self) -> Result<()> {
        self.validate()?;
        let path = config_file_path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create config directory {}", parent.display())
            })?;
        }
        let raw = toml::to_string_pretty(self).context("failed to serialize config")?;
        fs::write(&path, raw)
            .with_context(|| format!("failed to write config file at {}", path.display()))?;
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != SUPPORTED_VERSION {
            bail!(
                "unsupported config version {} (expected {})",
                self.version,
                SUPPORTED_VERSION
            );
        }

        if self.adb_path.trim().is_empty() {
            bail!("adb_path must not be empty");
        }

        for (alias, profile) in &self.profiles {
            validate_alias(alias)?;
            profile
                .validate()
                .with_context(|| format!("invalid profile '{alias}'"))?;
        }

        Ok(())
    }
}

impl DeviceProfile {
    pub fn validate(&self) -> Result<()> {
        match self {
            DeviceProfile::Usb { serial } => {
                if serial.trim().is_empty() {
                    bail!("usb serial must not be empty");
                }
            }
            DeviceProfile::TcpDirect { host, port } => {
                if host.trim().is_empty() {
                    bail!("tcp-direct host must not be empty");
                }
                if *port == 0 {
                    bail!("tcp-direct port must be > 0");
                }
            }
            DeviceProfile::TcpForward { via, remote_port } => {
                if *remote_port == 0 {
                    bail!("tcp-forward remote_port must be > 0");
                }
                via.validate()?;
            }
        }
        Ok(())
    }

    pub fn kind_name(&self) -> &'static str {
        match self {
            DeviceProfile::Usb { .. } => "usb",
            DeviceProfile::TcpDirect { .. } => "tcp-direct",
            DeviceProfile::TcpForward { .. } => "tcp-forward",
        }
    }
}

impl UpstreamRef {
    pub fn validate(&self) -> Result<()> {
        match self {
            UpstreamRef::Usb { serial } => {
                if serial.trim().is_empty() {
                    bail!("forward upstream usb serial must not be empty");
                }
            }
            UpstreamRef::TcpDirect { host, port } => {
                if host.trim().is_empty() {
                    bail!("forward upstream tcp-direct host must not be empty");
                }
                if *port == 0 {
                    bail!("forward upstream tcp-direct port must be > 0");
                }
            }
        }
        Ok(())
    }

    pub fn to_endpoint(&self) -> String {
        match self {
            UpstreamRef::Usb { serial } => serial.clone(),
            UpstreamRef::TcpDirect { host, port } => format!("{host}:{port}"),
        }
    }
}

pub fn config_dir() -> Result<PathBuf> {
    let base = dirs::config_dir().context("could not resolve user config directory")?;
    Ok(base.join("radb"))
}

pub fn config_file_path() -> Result<PathBuf> {
    Ok(config_dir()?.join(CONFIG_FILE_NAME))
}

pub fn validate_alias(alias: &str) -> Result<()> {
    let trimmed = alias.trim();
    if trimmed.is_empty() {
        bail!("alias must not be empty");
    }

    if trimmed
        .chars()
        .any(|ch| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
    {
        bail!("alias '{alias}' contains unsupported characters");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versioned_config_and_profiles() {
        let raw = r#"
version = 1
adb_path = "/usr/bin/adb"

[profiles.usb_dev]
kind = "usb"
serial = "R3CT30XXXX"

[profiles.wifi_dev]
kind = "tcp-direct"
host = "192.168.10.23"
port = 5555

[profiles.box_debug]
kind = "tcp-forward"
remote_port = 5555

[profiles.box_debug.via]
kind = "usb"
serial = "R3CT30XXXX"
"#;

        let config: RadbConfig = toml::from_str(raw).expect("valid toml");
        config.validate().expect("valid config");
        assert_eq!(config.version, 1);
        assert_eq!(config.profiles.len(), 3);
    }

    #[test]
    fn rejects_invalid_alias() {
        assert!(validate_alias("bad alias").is_err());
        assert!(validate_alias("good_alias").is_ok());
    }
}
