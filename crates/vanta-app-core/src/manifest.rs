use serde::{Deserialize, Serialize};
use std::fmt;

use crate::{
    permissions::{Capability, CapabilitySet},
    AppId, AppIdError, AppMetadata,
};

const SUPPORTED_SCHEMA_VERSION: u32 = 1;

/// Application manifest loaded from a vanta-app.toml file.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AppManifest {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub summary: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub launch: Option<LaunchMetadata>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LaunchMetadata {
    pub command: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ManifestError {
    Parse(String),
    UnsupportedSchema(u32),
    InvalidId,
    EmptyField(&'static str),
    InvalidCapability(String),
    DuplicateCapability(String),
    InvalidLaunchCommand,
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(message) => write!(f, "manifest parse error: {message}"),
            Self::UnsupportedSchema(version) => {
                write!(f, "unsupported manifest schema version: {version}")
            }
            Self::InvalidId => f.write_str("invalid application ID"),
            Self::EmptyField(field) => write!(f, "required field is empty: {field}"),
            Self::InvalidCapability(capability) => {
                write!(f, "unknown capability: {capability}")
            }
            Self::DuplicateCapability(capability) => {
                write!(f, "duplicate capability: {capability}")
            }
            Self::InvalidLaunchCommand => f.write_str("invalid launch command"),
        }
    }
}

impl std::error::Error for ManifestError {}

impl From<AppIdError> for ManifestError {
    fn from(_: AppIdError) -> Self {
        Self::InvalidId
    }
}

impl AppManifest {
    pub fn parse(input: &str) -> Result<Self, ManifestError> {
        let manifest: Self =
            toml::from_str(input).map_err(|error| ManifestError::Parse(error.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.schema_version != SUPPORTED_SCHEMA_VERSION {
            return Err(ManifestError::UnsupportedSchema(self.schema_version));
        }

        AppId::new(self.id.clone())?;

        for (field, value) in [
            ("name", self.name.as_str()),
            ("version", self.version.as_str()),
            ("summary", self.summary.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(ManifestError::EmptyField(field));
            }
        }

        let mut seen = std::collections::BTreeSet::new();
        for capability in &self.capabilities {
            let normalized = capability.trim().to_ascii_lowercase();
            if !seen.insert(normalized.clone()) {
                return Err(ManifestError::DuplicateCapability(normalized));
            }
            Self::parse_capability(&normalized)?;
        }

        if let Some(launch) = &self.launch {
            if launch.command.trim().is_empty()
                || launch.command.contains('\n')
                || launch.command.contains('\0')
            {
                return Err(ManifestError::InvalidLaunchCommand);
            }
        }

        Ok(())
    }

    pub fn app_id(&self) -> Result<AppId, ManifestError> {
        AppId::new(self.id.clone()).map_err(Into::into)
    }

    pub fn metadata(&self) -> Result<AppMetadata, ManifestError> {
        Ok(AppMetadata::new(
            self.app_id()?,
            self.name.clone(),
            self.version.clone(),
            self.summary.clone(),
        ))
    }

    pub fn capability_set(&self) -> Result<CapabilitySet, ManifestError> {
        let capabilities = self
            .capabilities
            .iter()
            .map(|value| Self::parse_capability(&value.trim().to_ascii_lowercase()))
            .collect::<Result<Vec<_>, _>>()?;

        Ok(CapabilitySet::from_iter(capabilities))
    }

    fn parse_capability(value: &str) -> Result<Capability, ManifestError> {
        match value {
            "filesystem-read" => Ok(Capability::FilesystemRead),
            "filesystem-write" => Ok(Capability::FilesystemWrite),
            "network" => Ok(Capability::Network),
            "notifications" => Ok(Capability::Notifications),
            "system-integration" => Ok(Capability::SystemIntegration),
            other => Err(ManifestError::InvalidCapability(other.to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"
schema_version = 1
id = "org.sorabbyngo.example"
name = "Example App"
version = "0.1.0"
summary = "Example application"
capabilities = ["network", "notifications"]
categories = ["Utility"]

[launch]
command = "example-app"
"#;

    #[test]
    fn parses_valid_manifest() {
        let manifest = AppManifest::parse(VALID).unwrap();
        assert_eq!(manifest.id, "org.sorabbyngo.example");
        assert_eq!(manifest.capabilities.len(), 2);
    }

    #[test]
    fn converts_manifest_metadata() {
        let manifest = AppManifest::parse(VALID).unwrap();
        let metadata = manifest.metadata().unwrap();
        assert_eq!(metadata.id.as_str(), "org.sorabbyngo.example");
        assert_eq!(metadata.name, "Example App");
    }

    #[test]
    fn converts_declared_capabilities() {
        let manifest = AppManifest::parse(VALID).unwrap();
        let set = manifest.capability_set().unwrap();
        assert!(set.contains(Capability::Network));
        assert!(set.contains(Capability::Notifications));
    }

    #[test]
    fn rejects_unsupported_schema() {
        let input = VALID.replace("schema_version = 1", "schema_version = 2");
        assert_eq!(
            AppManifest::parse(&input).unwrap_err(),
            ManifestError::UnsupportedSchema(2)
        );
    }

    #[test]
    fn rejects_invalid_id() {
        let input = VALID.replace("org.sorabbyngo.example", "invalid");
        assert_eq!(
            AppManifest::parse(&input).unwrap_err(),
            ManifestError::InvalidId
        );
    }

    #[test]
    fn rejects_unknown_capability() {
        let input = VALID.replace("network", "telepathy");
        assert!(matches!(
            AppManifest::parse(&input),
            Err(ManifestError::InvalidCapability(_))
        ));
    }

    #[test]
    fn rejects_duplicate_capabilities() {
        let input = VALID.replace(
            "capabilities = [\"network\", \"notifications\"]",
            "capabilities = [\"network\", \"network\"]",
        );
        assert!(matches!(
            AppManifest::parse(&input),
            Err(ManifestError::DuplicateCapability(_))
        ));
    }

    #[test]
    fn rejects_empty_name() {
        let input = VALID.replace("name = \"Example App\"", "name = \"\"");
        assert!(matches!(
            AppManifest::parse(&input),
            Err(ManifestError::EmptyField("name"))
        ));
    }

    #[test]
    fn rejects_invalid_launch_command() {
        let input = VALID.replace("command = \"example-app\"", "command = \"\"");
        assert_eq!(
            AppManifest::parse(&input).unwrap_err(),
            ManifestError::InvalidLaunchCommand
        );
    }

    #[test]
    fn accepts_manifest_without_optional_fields() {
        let input = r#"
schema_version = 1
id = "org.sorabbyngo.minimal"
name = "Minimal"
version = "1.0.0"
summary = "Minimal manifest"
"#;
        let manifest = AppManifest::parse(input).unwrap();
        assert!(manifest.capabilities.is_empty());
        assert!(manifest.categories.is_empty());
        assert!(manifest.launch.is_none());
    }
}
