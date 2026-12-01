use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use crate::{manifest::AppManifest, AppId};

/// In-memory registry of validated application manifests.
#[derive(Default)]
pub struct AppRegistry {
    entries: BTreeMap<String, AppManifest>,
    discovered_sources: BTreeMap<String, PathBuf>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum RegistryError {
    InvalidManifest(String),
    Duplicate(String),
    NotDiscovered(String),
    SourceMismatch(String),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidManifest(message) => write!(f, "invalid manifest: {message}"),
            Self::Duplicate(id) => write!(f, "application already registered: {id}"),
            Self::NotDiscovered(id) => write!(f, "application is not filesystem-discovered: {id}"),
            Self::SourceMismatch(id) => write!(
                f,
                "installation source does not match registered source: {id}"
            ),
        }
    }
}

impl std::error::Error for RegistryError {}

impl AppRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Validate and register a manifest. Existing entries are never overwritten.
    pub fn register(&mut self, manifest: AppManifest) -> Result<(), RegistryError> {
        manifest
            .validate()
            .map_err(|error| RegistryError::InvalidManifest(error.to_string()))?;

        let id = manifest.id.clone();
        if self.entries.contains_key(&id) {
            return Err(RegistryError::Duplicate(id));
        }

        self.entries.insert(id, manifest);
        Ok(())
    }

    /// Register an application discovered from the filesystem.
    /// The source directory is tracked separately from the manifest.
    pub fn register_discovered(
        &mut self,
        manifest: AppManifest,
        source: PathBuf,
    ) -> Result<(), RegistryError> {
        let id = manifest.id.clone();
        self.register(manifest)?;
        self.discovered_sources.insert(id, source);
        Ok(())
    }

    /// Return the source directory for a filesystem-discovered application.
    pub fn discovered_source(&self, id: &AppId) -> Option<&PathBuf> {
        self.discovered_sources.get(id.as_str())
    }

    /// Whether an existing application entry was registered manually.
    pub fn is_manual(&self, id: &AppId) -> bool {
        self.entries.contains_key(id.as_str()) && !self.discovered_sources.contains_key(id.as_str())
    }

    /// Remove only filesystem-discovered entries, preserving manually
    /// registered applications.
    pub fn clear_discovered(&mut self) {
        let discovered_ids: BTreeSet<String> = self.discovered_sources.keys().cloned().collect();

        for id in discovered_ids {
            self.entries.remove(&id);
        }

        self.discovered_sources.clear();
    }

    /// Atomically replace the filesystem-discovered catalog.
    ///
    /// All manifests are validated and manual-entry collisions are checked
    /// before the existing discovered catalog is modified.
    pub fn replace_discovered_catalog(
        &mut self,
        applications: Vec<(AppManifest, PathBuf)>,
    ) -> Result<(), RegistryError> {
        let mut staged_entries = BTreeMap::new();
        let mut staged_sources = BTreeMap::new();

        for (manifest, source) in applications {
            manifest
                .validate()
                .map_err(|error| RegistryError::InvalidManifest(error.to_string()))?;

            let id = manifest.id.clone();

            if self.is_manual(
                &AppId::new(id.clone()).map_err(|_| {
                    RegistryError::InvalidManifest("invalid application ID".to_owned())
                })?,
            ) {
                return Err(RegistryError::Duplicate(id));
            }

            if staged_entries.contains_key(&id) {
                return Err(RegistryError::Duplicate(id));
            }

            staged_sources.insert(id.clone(), source);
            staged_entries.insert(id, manifest);
        }

        let old_discovered_ids: Vec<String> = self.discovered_sources.keys().cloned().collect();

        for id in old_discovered_ids {
            self.entries.remove(&id);
        }

        self.entries.extend(staged_entries);
        self.discovered_sources = staged_sources;

        Ok(())
    }

    pub fn get(&self, id: &AppId) -> Option<&AppManifest> {
        self.entries.get(id.as_str())
    }

    /// Remove a filesystem-discovered entry only when its recorded source matches.
    pub fn remove_discovered(
        &mut self,
        id: &AppId,
        expected_source: &std::path::Path,
    ) -> Result<AppManifest, RegistryError> {
        let source = self
            .discovered_sources
            .get(id.as_str())
            .ok_or_else(|| RegistryError::NotDiscovered(id.to_string()))?;

        if source != expected_source {
            return Err(RegistryError::SourceMismatch(id.to_string()));
        }

        // Validate both maps before mutating either one.
        if !self.entries.contains_key(id.as_str()) {
            return Err(RegistryError::NotDiscovered(id.to_string()));
        }

        let manifest = self
            .entries
            .remove(id.as_str())
            .ok_or_else(|| RegistryError::NotDiscovered(id.to_string()))?;

        self.discovered_sources.remove(id.as_str());
        Ok(manifest)
    }

    pub fn remove(&mut self, id: &AppId) -> Option<AppManifest> {
        self.discovered_sources.remove(id.as_str());
        self.entries.remove(id.as_str())
    }

    /// Iterate in deterministic application-ID order.
    pub fn list(&self) -> impl Iterator<Item = &AppManifest> {
        self.entries.values()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str, name: &str) -> AppManifest {
        AppManifest {
            schema_version: 1,
            id: id.to_owned(),
            name: name.to_owned(),
            version: "1.0.0".to_owned(),
            summary: format!("{name} application"),
            capabilities: vec![],
            categories: vec![],
            launch: None,
        }
    }

    fn app_id(value: &str) -> AppId {
        AppId::new(value).unwrap()
    }

    #[test]
    fn registers_and_retrieves_manifest() {
        let mut registry = AppRegistry::new();
        registry
            .register(manifest("org.sorabbyngo.alpha", "Alpha"))
            .unwrap();

        let retrieved = registry.get(&app_id("org.sorabbyngo.alpha")).unwrap();
        assert_eq!(retrieved.name, "Alpha");
        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn rejects_duplicate_ids_without_overwriting() {
        let mut registry = AppRegistry::new();
        registry
            .register(manifest("org.sorabbyngo.alpha", "Alpha"))
            .unwrap();

        assert_eq!(
            registry.register(manifest("org.sorabbyngo.alpha", "Replacement")),
            Err(RegistryError::Duplicate("org.sorabbyngo.alpha".to_owned()))
        );

        assert_eq!(
            registry.get(&app_id("org.sorabbyngo.alpha")).unwrap().name,
            "Alpha"
        );
    }

    #[test]
    fn rejects_invalid_manifest() {
        let mut registry = AppRegistry::new();
        let mut invalid = manifest("org.sorabbyngo.alpha", "Alpha");
        invalid.schema_version = 99;

        assert!(matches!(
            registry.register(invalid),
            Err(RegistryError::InvalidManifest(_))
        ));
        assert!(registry.is_empty());
    }

    #[test]
    fn removes_registered_application() {
        let mut registry = AppRegistry::new();
        registry
            .register(manifest("org.sorabbyngo.alpha", "Alpha"))
            .unwrap();

        assert!(registry.remove(&app_id("org.sorabbyngo.alpha")).is_some());
        assert!(registry.remove(&app_id("org.sorabbyngo.alpha")).is_none());
        assert!(registry.is_empty());
    }

    #[test]
    fn lists_in_deterministic_id_order() {
        let mut registry = AppRegistry::new();
        registry
            .register(manifest("org.sorabbyngo.zeta", "Zeta"))
            .unwrap();
        registry
            .register(manifest("org.sorabbyngo.alpha", "Alpha"))
            .unwrap();
        registry
            .register(manifest("org.sorabbyngo.beta", "Beta"))
            .unwrap();

        let ids: Vec<_> = registry.list().map(|app| app.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "org.sorabbyngo.alpha",
                "org.sorabbyngo.beta",
                "org.sorabbyngo.zeta",
            ]
        );
    }

    #[test]
    fn unknown_application_returns_none() {
        let registry = AppRegistry::new();
        assert!(registry.get(&app_id("org.sorabbyngo.missing")).is_none());
    }
}
