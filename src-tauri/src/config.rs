//! Cihaz ayarları (config.json): hangi modda çalıştığı, ana ünite adı/PIN'i,
//! kumanda ise hangi ana üniteye bağlı olduğu.

use std::fs;
use std::path::Path;

use announce_core::api::{new_key, DEFAULT_PORT};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Hoparlöre bağlı cihaz: zilleri çalar, ağdan yönetilebilir.
    Main,
    /// Başka bir cihazdaki ana üniteyi yönetir; kendisi zil çalmaz.
    Remote,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteTarget {
    pub host: String,
    pub port: u16,
    pub key: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub mode: Option<Mode>,
    #[serde(default = "default_name")]
    pub device_name: String,
    #[serde(default = "new_key")]
    pub key: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub remote: Option<RemoteTarget>,
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

fn default_name() -> String {
    hostname().unwrap_or_else(|| "Renstek Announce".into())
}

fn hostname() -> Option<String> {
    let from_env = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).ok();
    let from_file = || fs::read_to_string("/etc/hostname").ok();
    from_env
        .or_else(from_file)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "localhost")
}

impl Default for AppConfig {
    fn default() -> Self {
        Self { mode: None, device_name: default_name(), key: new_key(), port: DEFAULT_PORT, remote: None }
    }
}

impl AppConfig {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        fs::rename(&tmp, path).map_err(|e| e.to_string())
    }
}
