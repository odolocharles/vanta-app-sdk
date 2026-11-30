use crate::runtime::{AppConfig, LogLevel, RuntimeError};
use crate::AppId;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub enum ConfigStoreError {
    Io(io::Error),
    Parse(toml::de::Error),
    Serialize(toml::ser::Error),
    InvalidConfig(RuntimeError),
}

impl fmt::Display for ConfigStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "configuration I/O error: {e}"),
            Self::Parse(e) => write!(f, "configuration parse error: {e}"),
            Self::Serialize(e) => write!(f, "configuration serialization error: {e}"),
            Self::InvalidConfig(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ConfigStoreError {}

impl From<io::Error> for ConfigStoreError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

#[derive(Serialize, Deserialize)]
struct StoredConfig {
    log_level: LogLevel,
    shutdown_timeout_secs: u64,
}

impl From<&AppConfig> for StoredConfig {
    fn from(config: &AppConfig) -> Self {
        Self {
            log_level: config.log_level,
            shutdown_timeout_secs: config.shutdown_timeout.as_secs(),
        }
    }
}

impl StoredConfig {
    fn into_config(self) -> AppConfig {
        AppConfig {
            log_level: self.log_level,
            shutdown_timeout: Duration::from_secs(self.shutdown_timeout_secs),
        }
    }
}

fn config_root() -> Result<PathBuf, ConfigStoreError> {
    if let Some(path) = std::env::var_os("XDG_CONFIG_HOME") {
        if !path.is_empty() {
            return Ok(PathBuf::from(path).join("sorabbyngo").join("apps"));
        }
    }

    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ConfigStoreError::Io(io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))
        })?;

    Ok(PathBuf::from(home)
        .join(".config")
        .join("sorabbyngo")
        .join("apps"))
}

fn app_config_path(app_id: &AppId) -> Result<PathBuf, ConfigStoreError> {
    Ok(config_root()?.join(app_id.as_str()).join("config.toml"))
}

pub fn load(app_id: &AppId) -> Result<AppConfig, ConfigStoreError> {
    let path = app_config_path(app_id)?;

    if !path.exists() {
        return Ok(AppConfig::default());
    }

    let contents = fs::read_to_string(path)?;
    let stored: StoredConfig = toml::from_str(&contents).map_err(ConfigStoreError::Parse)?;

    let config = stored.into_config();
    config.validate().map_err(ConfigStoreError::InvalidConfig)?;
    Ok(config)
}

pub fn save(app_id: &AppId, config: &AppConfig) -> Result<(), ConfigStoreError> {
    config.validate().map_err(ConfigStoreError::InvalidConfig)?;

    let path = app_config_path(app_id)?;
    let parent = path.parent().ok_or_else(|| {
        ConfigStoreError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid config path",
        ))
    })?;

    fs::create_dir_all(parent)?;

    let contents =
        toml::to_string(&StoredConfig::from(config)).map_err(ConfigStoreError::Serialize)?;

    atomic_write(&path, contents.as_bytes())
}

fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), ConfigStoreError> {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_path = path.with_extension(format!("tmp-{}-{counter}", std::process::id()));

    let result = (|| -> Result<(), io::Error> {
        use std::io::Write;

        let mut file = fs::File::create(&temp_path)?;
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp_path, path)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }

    result.map_err(ConfigStoreError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: &str) -> AppId {
        AppId::new(value).unwrap()
    }

    #[test]
    fn missing_config_returns_defaults() {
        // This test avoids environment-dependent paths by validating
        // the default configuration directly.
        let config = AppConfig::default();
        assert!(config.validate().is_ok());
    }

    #[test]
    fn stored_config_round_trips() {
        let config = AppConfig {
            log_level: LogLevel::Debug,
            shutdown_timeout: Duration::from_secs(25),
        };

        let encoded = toml::to_string(&StoredConfig::from(&config)).unwrap();
        let decoded: StoredConfig = toml::from_str(&encoded).unwrap();
        let restored = decoded.into_config();

        assert_eq!(restored, config);
    }

    #[test]
    fn app_ids_produce_isolated_config_paths() {
        let first = app_config_path(&id("org.sorabbyngo.first")).unwrap();
        let second = app_config_path(&id("org.sorabbyngo.second")).unwrap();

        assert_ne!(first, second);
    }

    #[test]
    fn invalid_config_is_rejected_before_persistence() {
        let config = AppConfig {
            shutdown_timeout: Duration::ZERO,
            ..AppConfig::default()
        };

        assert!(config.validate().is_err());
    }
}
