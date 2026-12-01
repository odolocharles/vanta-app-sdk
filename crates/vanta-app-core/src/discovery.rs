use std::fmt;
use std::fs;
use std::path::PathBuf;

use crate::{manifest::AppManifest, registry::AppRegistry, AppId};

const MANIFEST_FILE: &str = "vanta-app.toml";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveryIssue {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DiscoveryReport {
    pub registered_ids: Vec<String>,
    pub issues: Vec<DiscoveryIssue>,
}

impl DiscoveryReport {
    pub fn registered_count(&self) -> usize {
        self.registered_ids.len()
    }

    pub fn issue_count(&self) -> usize {
        self.issues.len()
    }
}

impl fmt::Display for DiscoveryIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.message)
    }
}

/// Scan application roots for directories containing vanta-app.toml.
///
/// Discovery is read-only. It parses and validates manifests, registers valid
/// applications, and records failures without aborting the entire scan.
pub fn discover_apps(roots: &[PathBuf], registry: &mut AppRegistry) -> DiscoveryReport {
    let mut report = DiscoveryReport::default();

    for root in roots {
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) => {
                report.issues.push(DiscoveryIssue {
                    path: root.clone(),
                    message: format!("cannot read discovery root: {error}"),
                });
                continue;
            }
        };

        let mut directories = Vec::new();

        for entry in entries {
            match entry {
                Ok(entry) => match entry.file_type() {
                    Ok(file_type) if file_type.is_dir() => {
                        directories.push(entry.path());
                    }
                    Ok(_) => {}
                    Err(error) => report.issues.push(DiscoveryIssue {
                        path: entry.path(),
                        message: format!("cannot inspect entry: {error}"),
                    }),
                },
                Err(error) => report.issues.push(DiscoveryIssue {
                    path: root.clone(),
                    message: format!("cannot read directory entry: {error}"),
                }),
            }
        }

        directories.sort();

        for directory in directories {
            let manifest_path = directory.join(MANIFEST_FILE);

            let input = match fs::read_to_string(&manifest_path) {
                Ok(input) => input,
                Err(error) => {
                    report.issues.push(DiscoveryIssue {
                        path: manifest_path,
                        message: format!("cannot read manifest: {error}"),
                    });
                    continue;
                }
            };

            let manifest = match AppManifest::parse(&input) {
                Ok(manifest) => manifest,
                Err(error) => {
                    report.issues.push(DiscoveryIssue {
                        path: manifest_path,
                        message: error.to_string(),
                    });
                    continue;
                }
            };

            let id = manifest.id.clone();

            match registry.register_discovered(manifest, directory.clone()) {
                Ok(()) => report.registered_ids.push(id),
                Err(error) => report.issues.push(DiscoveryIssue {
                    path: manifest_path,
                    message: error.to_string(),
                }),
            }
        }
    }

    report
}

/// Refresh the filesystem-discovered catalog from the supplied application roots.
///
/// Valid manifests are staged before the registry is updated. Invalid entries,
/// duplicate IDs, and collisions with manually registered apps are reported.
/// Manually registered entries are preserved.
pub fn refresh_apps(roots: &[PathBuf], registry: &mut AppRegistry) -> DiscoveryReport {
    let mut report = DiscoveryReport::default();
    let mut staged = Vec::new();
    let mut seen_ids = std::collections::BTreeSet::new();
    let mut scan_incomplete = false;

    for root in roots {
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) => {
                scan_incomplete = true;
                report.issues.push(DiscoveryIssue {
                    path: root.clone(),
                    message: format!("cannot read discovery root: {error}"),
                });
                continue;
            }
        };

        let mut directories = Vec::new();

        for entry in entries {
            match entry {
                Ok(entry) => match entry.file_type() {
                    Ok(file_type) if file_type.is_dir() => directories.push(entry.path()),
                    Ok(_) => {}
                    Err(error) => {
                        scan_incomplete = true;
                        report.issues.push(DiscoveryIssue {
                            path: entry.path(),
                            message: format!("cannot inspect entry: {error}"),
                        });
                    }
                },
                Err(error) => {
                    scan_incomplete = true;
                    report.issues.push(DiscoveryIssue {
                        path: root.clone(),
                        message: format!("cannot read directory entry: {error}"),
                    });
                }
            }
        }

        directories.sort();

        for directory in directories {
            let manifest_path = directory.join(MANIFEST_FILE);

            let input = match fs::read_to_string(&manifest_path) {
                Ok(input) => input,
                Err(error) => {
                    report.issues.push(DiscoveryIssue {
                        path: manifest_path,
                        message: format!("cannot read manifest: {error}"),
                    });
                    continue;
                }
            };

            let manifest = match AppManifest::parse(&input) {
                Ok(manifest) => manifest,
                Err(error) => {
                    report.issues.push(DiscoveryIssue {
                        path: manifest_path,
                        message: error.to_string(),
                    });
                    continue;
                }
            };

            let id = manifest.id.clone();

            let app_id = match AppId::new(id.clone()) {
                Ok(app_id) => app_id,
                Err(error) => {
                    report.issues.push(DiscoveryIssue {
                        path: manifest_path,
                        message: error.to_string(),
                    });
                    continue;
                }
            };

            if registry.is_manual(&app_id) {
                report.issues.push(DiscoveryIssue {
                    path: manifest_path,
                    message: format!(
                        "application ID conflicts with a manually registered app: {id}"
                    ),
                });
                continue;
            }

            if !seen_ids.insert(id.clone()) {
                report.issues.push(DiscoveryIssue {
                    path: manifest_path,
                    message: format!("duplicate discovered application ID: {id}"),
                });
                continue;
            }

            staged.push((manifest, directory));
        }
    }

    if scan_incomplete {
        report.issues.push(DiscoveryIssue {
            path: roots.first().cloned().unwrap_or_default(),
            message: "catalog refresh aborted; previous discovered catalog preserved because scanning was incomplete".to_owned(),
        });
        return report;
    }

    let staged_ids: Vec<String> = staged
        .iter()
        .map(|(manifest, _)| manifest.id.clone())
        .collect();

    match registry.replace_discovered_catalog(staged) {
        Ok(()) => report.registered_ids = staged_ids,
        Err(error) => {
            report.issues.push(DiscoveryIssue {
                path: roots.first().cloned().unwrap_or_default(),
                message: format!("catalog refresh failed; previous catalog preserved: {error}"),
            });
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("vanta-discovery-test-{}-{id}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn app(&self, directory: &str, manifest: &str) -> PathBuf {
            let path = self.0.join(directory);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join(MANIFEST_FILE), manifest).unwrap();
            path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn valid_manifest(id: &str, name: &str) -> String {
        format!(
            r#"
schema_version = 1
id = "{id}"
name = "{name}"
version = "1.0.0"
summary = "{name} application"
"#
        )
    }

    #[test]
    fn discovers_valid_applications() {
        let temp = TestDir::new();
        temp.app("alpha", &valid_manifest("org.sorabbyngo.alpha", "Alpha"));
        temp.app("beta", &valid_manifest("org.sorabbyngo.beta", "Beta"));

        let mut registry = AppRegistry::new();
        let report = discover_apps(std::slice::from_ref(&temp.0), &mut registry);

        assert_eq!(report.registered_count(), 2);
        assert_eq!(report.issue_count(), 0);
        assert_eq!(registry.len(), 2);
    }

    #[test]
    fn reports_invalid_manifest_and_continues() {
        let temp = TestDir::new();
        temp.app("invalid", "not valid TOML [[[");
        temp.app("valid", &valid_manifest("org.sorabbyngo.valid", "Valid"));

        let mut registry = AppRegistry::new();
        let report = discover_apps(std::slice::from_ref(&temp.0), &mut registry);

        assert_eq!(report.registered_count(), 1);
        assert_eq!(report.issue_count(), 1);
        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn reports_missing_manifest_and_continues() {
        let temp = TestDir::new();
        fs::create_dir_all(temp.0.join("missing")).unwrap();
        temp.app("valid", &valid_manifest("org.sorabbyngo.valid", "Valid"));

        let mut registry = AppRegistry::new();
        let report = discover_apps(std::slice::from_ref(&temp.0), &mut registry);

        assert_eq!(report.registered_count(), 1);
        assert_eq!(report.issue_count(), 1);
    }

    #[test]
    fn rejects_duplicate_ids_across_directories() {
        let temp = TestDir::new();
        temp.app("first", &valid_manifest("org.sorabbyngo.alpha", "Alpha"));
        temp.app(
            "second",
            &valid_manifest("org.sorabbyngo.alpha", "Replacement"),
        );

        let mut registry = AppRegistry::new();
        let report = discover_apps(std::slice::from_ref(&temp.0), &mut registry);

        assert_eq!(report.registered_count(), 1);
        assert_eq!(report.issue_count(), 1);
        assert_eq!(registry.list().next().unwrap().name, "Alpha");
    }

    #[test]
    fn reports_unreadable_root() {
        let missing =
            std::env::temp_dir().join(format!("vanta-discovery-missing-{}", std::process::id()));

        let mut registry = AppRegistry::new();
        let report = discover_apps(&[missing], &mut registry);

        assert_eq!(report.registered_count(), 0);
        assert_eq!(report.issue_count(), 1);
    }

    #[test]
    fn ignores_non_directory_entries() {
        let temp = TestDir::new();
        fs::write(temp.0.join("ordinary-file"), "ignored").unwrap();

        let mut registry = AppRegistry::new();
        let report = discover_apps(std::slice::from_ref(&temp.0), &mut registry);

        assert_eq!(report.registered_count(), 0);
        assert_eq!(report.issue_count(), 0);
    }

    #[test]
    fn refresh_replaces_stale_discovered_entries() {
        let temp = TestDir::new();
        temp.app("alpha", &valid_manifest("org.sorabbyngo.alpha", "Alpha"));

        let mut registry = AppRegistry::new();
        let first = refresh_apps(std::slice::from_ref(&temp.0), &mut registry);

        assert_eq!(first.registered_count(), 1);
        assert!(registry
            .get(&AppId::new("org.sorabbyngo.alpha").unwrap())
            .is_some());

        fs::remove_dir_all(temp.0.join("alpha")).unwrap();

        let second = refresh_apps(std::slice::from_ref(&temp.0), &mut registry);

        assert_eq!(second.registered_count(), 0);
        assert!(registry
            .get(&AppId::new("org.sorabbyngo.alpha").unwrap())
            .is_none());
        assert!(registry.is_empty());
    }

    #[test]
    fn refresh_empty_root_clears_discovered_catalog() {
        let temp = TestDir::new();
        temp.app("alpha", &valid_manifest("org.sorabbyngo.alpha", "Alpha"));

        let mut registry = AppRegistry::new();
        refresh_apps(std::slice::from_ref(&temp.0), &mut registry);

        fs::remove_dir_all(temp.0.join("alpha")).unwrap();

        let report = refresh_apps(std::slice::from_ref(&temp.0), &mut registry);

        assert_eq!(report.issue_count(), 0);
        assert_eq!(report.registered_count(), 0);
        assert!(registry.is_empty());
    }

    #[test]
    fn refresh_preserves_catalog_on_incomplete_scan() {
        let temp = TestDir::new();
        temp.app("alpha", &valid_manifest("org.sorabbyngo.alpha", "Alpha"));

        let mut registry = AppRegistry::new();
        refresh_apps(std::slice::from_ref(&temp.0), &mut registry);

        let missing_root = temp.0.join("missing-root");
        let report = refresh_apps(&[missing_root], &mut registry);

        assert!(report.issue_count() > 0);
        assert!(registry
            .get(&AppId::new("org.sorabbyngo.alpha").unwrap())
            .is_some());
        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn refresh_preserves_manual_entries() {
        let temp = TestDir::new();
        temp.app(
            "discovered",
            &valid_manifest("org.sorabbyngo.discovered", "Discovered"),
        );

        let manual =
            AppManifest::parse(&valid_manifest("org.sorabbyngo.manual", "Manual")).unwrap();

        let mut registry = AppRegistry::new();
        registry.register(manual).unwrap();

        let report = refresh_apps(std::slice::from_ref(&temp.0), &mut registry);

        assert_eq!(report.issue_count(), 0);
        assert_eq!(registry.len(), 2);
        assert!(registry
            .get(&AppId::new("org.sorabbyngo.manual").unwrap())
            .is_some());
        assert!(registry
            .get(&AppId::new("org.sorabbyngo.discovered").unwrap())
            .is_some());
    }

    #[test]
    fn refresh_reports_duplicate_discovered_ids() {
        let temp = TestDir::new();
        temp.app("first", &valid_manifest("org.sorabbyngo.alpha", "Alpha"));
        temp.app(
            "second",
            &valid_manifest("org.sorabbyngo.alpha", "Duplicate"),
        );

        let mut registry = AppRegistry::new();
        let report = refresh_apps(std::slice::from_ref(&temp.0), &mut registry);

        assert_eq!(report.registered_count(), 1);
        assert_eq!(report.issue_count(), 1);
        assert_eq!(registry.len(), 1);
        assert_eq!(
            registry
                .get(&AppId::new("org.sorabbyngo.alpha").unwrap())
                .unwrap()
                .name,
            "Alpha"
        );
    }

    #[test]
    fn refresh_preserves_catalog_when_one_of_multiple_roots_fails() {
        let initial = TestDir::new();
        initial.app("alpha", &valid_manifest("org.sorabbyngo.alpha", "Alpha"));

        let valid_root = TestDir::new();
        valid_root.app("beta", &valid_manifest("org.sorabbyngo.beta", "Beta"));

        let mut registry = AppRegistry::new();
        refresh_apps(std::slice::from_ref(&initial.0), &mut registry);

        let missing_root = valid_root.0.join("missing-root");
        let report = refresh_apps(&[valid_root.0.clone(), missing_root], &mut registry);

        assert!(report.issue_count() > 0);
        assert_eq!(registry.len(), 1);
        assert!(registry
            .get(&AppId::new("org.sorabbyngo.alpha").unwrap())
            .is_some());
        assert!(registry
            .get(&AppId::new("org.sorabbyngo.beta").unwrap())
            .is_none());
    }

    #[test]
    fn refresh_reports_manual_id_collision() {
        let temp = TestDir::new();
        temp.app(
            "collision",
            &valid_manifest("org.sorabbyngo.manual", "Scanned"),
        );
        temp.app("valid", &valid_manifest("org.sorabbyngo.valid", "Valid"));

        let manual =
            AppManifest::parse(&valid_manifest("org.sorabbyngo.manual", "Manual")).unwrap();

        let mut registry = AppRegistry::new();
        registry.register(manual).unwrap();

        let report = refresh_apps(std::slice::from_ref(&temp.0), &mut registry);

        assert_eq!(report.registered_count(), 1);
        assert_eq!(report.issue_count(), 1);
        assert_eq!(registry.len(), 2);
        assert_eq!(
            registry
                .get(&AppId::new("org.sorabbyngo.manual").unwrap())
                .unwrap()
                .name,
            "Manual"
        );
        assert!(registry
            .get(&AppId::new("org.sorabbyngo.valid").unwrap())
            .is_some());
    }
}
