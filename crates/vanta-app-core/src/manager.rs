use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use crate::{
    discovery::{self, DiscoveryReport},
    manifest::AppManifest,
    process::{AppProcessSupervisor, ProcessError, ProcessInfo},
    registry::{AppRegistry, RegistryError},
    runtime::{AppRuntime, RuntimeState},
    AppId,
};

#[derive(Debug)]
pub enum AppManagerError {
    Registry(RegistryError),
    Manifest(String),
    Config(crate::config_store::ConfigStoreError),
    Runtime(crate::runtime::RuntimeError),
    Process(ProcessError),
    UnknownApp(String),
    AlreadyManaged(String),
    NotManaged(String),
    ManagedForRemoval(String),
}

impl fmt::Display for AppManagerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Registry(error) => write!(f, "{error}"),
            Self::Manifest(message) => write!(f, "manifest error: {message}"),
            Self::Config(error) => write!(f, "{error}"),
            Self::Runtime(error) => write!(f, "{error}"),
            Self::Process(error) => write!(f, "{error}"),
            Self::UnknownApp(id) => write!(f, "application not registered: {id}"),
            Self::AlreadyManaged(id) => write!(f, "application already managed: {id}"),
            Self::NotManaged(id) => write!(f, "application is not managed: {id}"),
            Self::ManagedForRemoval(id) => {
                write!(
                    f,
                    "application must stop all managed runtimes and processes before removal: {id}"
                )
            }
        }
    }
}

impl std::error::Error for AppManagerError {}

impl From<RegistryError> for AppManagerError {
    fn from(value: RegistryError) -> Self {
        Self::Registry(value)
    }
}

impl From<crate::config_store::ConfigStoreError> for AppManagerError {
    fn from(value: crate::config_store::ConfigStoreError) -> Self {
        Self::Config(value)
    }
}

impl From<crate::runtime::RuntimeError> for AppManagerError {
    fn from(value: crate::runtime::RuntimeError) -> Self {
        Self::Runtime(value)
    }
}

impl From<ProcessError> for AppManagerError {
    fn from(value: ProcessError) -> Self {
        Self::Process(value)
    }
}

/// Coordinates application catalog operations, in-process runtimes, and child processes.
///
/// Child processes are managed by a dedicated supervisor. This manager does not
/// enforce OS-level sandboxing; process capabilities remain metadata until a
/// platform-level security boundary is implemented.
#[derive(Default)]
pub struct AppManager {
    registry: AppRegistry,
    managed: BTreeMap<String, AppRuntime>,
    processes: AppProcessSupervisor,
}

impl AppManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, manifest: AppManifest) -> Result<(), AppManagerError> {
        self.registry.register(manifest)?;
        Ok(())
    }

    /// Register an application discovered from an installed filesystem location.
    pub fn register_discovered(
        &mut self,
        manifest: AppManifest,
        source: PathBuf,
    ) -> Result<(), AppManagerError> {
        self.registry.register_discovered(manifest, source)?;
        Ok(())
    }

    /// Unregister a filesystem-discovered app only when it is not managed
    /// and its registered installation source matches the expected source.
    pub fn unregister_discovered_app(
        &mut self,
        id: &AppId,
        expected_source: &std::path::Path,
    ) -> Result<AppManifest, AppManagerError> {
        if self.managed.contains_key(id.as_str()) {
            return Err(AppManagerError::ManagedForRemoval(id.to_string()));
        }

        // Reap an exited child before deciding whether package removal is safe.
        if self.processes.is_active(id) {
            self.processes.poll_app(id)?;
            if self.processes.is_active(id) {
                return Err(AppManagerError::ManagedForRemoval(id.to_string()));
            }
        }

        Ok(self.registry.remove_discovered(id, expected_source)?)
    }

    /// Launch an installed, filesystem-discovered application.
    pub fn start_process(&mut self, id: &AppId) -> Result<ProcessInfo, AppManagerError> {
        Ok(self.processes.start_app(&self.registry, id)?)
    }

    /// Check a child process and reap it if it has exited.
    pub fn poll_process(&mut self, id: &AppId) -> Result<ProcessInfo, AppManagerError> {
        Ok(self.processes.poll_app(id)?)
    }

    /// Request graceful termination of a managed child process.
    pub fn stop_process(&mut self, id: &AppId) -> Result<ProcessInfo, AppManagerError> {
        Ok(self.processes.stop_app(id)?)
    }

    /// Return IDs whose child processes have not yet been reaped.
    pub fn active_process_ids(&self) -> Vec<String> {
        self.processes.active_ids()
    }

    pub fn refresh(&mut self, roots: &[PathBuf]) -> DiscoveryReport {
        discovery::refresh_apps(roots, &mut self.registry)
    }

    pub fn registry(&self) -> &AppRegistry {
        &self.registry
    }

    pub fn list_apps(&self) -> Vec<&AppManifest> {
        self.registry.list().collect()
    }

    pub fn managed_ids(&self) -> Vec<String> {
        self.managed.keys().cloned().collect()
    }

    pub fn initialize_app(&mut self, id: &AppId) -> Result<(), AppManagerError> {
        let key = id.as_str().to_owned();

        if self.managed.contains_key(&key) {
            return Err(AppManagerError::AlreadyManaged(key));
        }

        let manifest = self
            .registry
            .get(id)
            .ok_or_else(|| AppManagerError::UnknownApp(key.clone()))?
            .clone();

        let metadata = manifest
            .metadata()
            .map_err(|error| AppManagerError::Manifest(error.to_string()))?;

        let capabilities = manifest
            .capability_set()
            .map_err(|error| AppManagerError::Manifest(error.to_string()))?;

        let context = crate::AppContext::with_capabilities(metadata, capabilities);
        let config = crate::runtime::AppConfig::load_for_app(id)?;

        let mut runtime = AppRuntime::new(context, config)?;
        runtime.initialize()?;

        self.managed.insert(key, runtime);
        Ok(())
    }

    pub fn activate_app(&mut self, id: &AppId) -> Result<(), AppManagerError> {
        self.managed
            .get_mut(id.as_str())
            .ok_or_else(|| AppManagerError::NotManaged(id.to_string()))?
            .activate()?;

        Ok(())
    }

    pub fn shutdown_app(&mut self, id: &AppId) -> Result<(), AppManagerError> {
        let runtime = self
            .managed
            .get_mut(id.as_str())
            .ok_or_else(|| AppManagerError::NotManaged(id.to_string()))?;

        runtime.shutdown()?;
        self.managed.remove(id.as_str());
        Ok(())
    }

    pub fn runtime_state(&self, id: &AppId) -> Option<RuntimeState> {
        self.managed.get(id.as_str()).map(AppRuntime::state)
    }

    pub fn runtime(&self, id: &AppId) -> Option<&AppRuntime> {
        self.managed.get(id.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::Capability;
    use crate::process::ProcessStatus;
    use crate::runtime::RuntimeState;

    fn app_id(value: &str) -> AppId {
        AppId::new(value).unwrap()
    }

    fn manifest() -> AppManifest {
        AppManifest {
            schema_version: 1,
            id: "org.sorabbyngo.manager-test".to_owned(),
            name: "Manager Test".to_owned(),
            version: "1.0.0".to_owned(),
            summary: "Application manager test".to_owned(),
            capabilities: vec!["network".to_owned()],
            categories: vec![],
            launch: None,
        }
    }

    #[test]
    fn initializes_registered_app() {
        let mut manager = AppManager::new();
        manager.register(manifest()).unwrap();

        let id = app_id("org.sorabbyngo.manager-test");
        manager.initialize_app(&id).unwrap();

        assert_eq!(manager.runtime_state(&id), Some(RuntimeState::Initialized));
        assert_eq!(manager.managed_ids(), vec![id.to_string()]);
    }

    #[test]
    fn activation_requires_initialized_runtime() {
        let mut manager = AppManager::new();
        let id = app_id("org.sorabbyngo.manager-test");

        assert!(matches!(
            manager.activate_app(&id),
            Err(AppManagerError::NotManaged(_))
        ));

        manager.register(manifest()).unwrap();
        manager.initialize_app(&id).unwrap();
        manager.activate_app(&id).unwrap();

        assert_eq!(manager.runtime_state(&id), Some(RuntimeState::Active));
    }

    #[test]
    fn rejects_duplicate_initialization() {
        let mut manager = AppManager::new();
        manager.register(manifest()).unwrap();

        let id = app_id("org.sorabbyngo.manager-test");
        manager.initialize_app(&id).unwrap();

        assert!(matches!(
            manager.initialize_app(&id),
            Err(AppManagerError::AlreadyManaged(_))
        ));
    }

    #[test]
    fn shutdown_releases_managed_runtime() {
        let mut manager = AppManager::new();
        manager.register(manifest()).unwrap();

        let id = app_id("org.sorabbyngo.manager-test");
        manager.initialize_app(&id).unwrap();
        manager.activate_app(&id).unwrap();
        manager.shutdown_app(&id).unwrap();

        assert_eq!(manager.runtime_state(&id), None);
        assert!(manager.managed_ids().is_empty());
    }

    #[test]
    fn unknown_app_cannot_be_initialized() {
        let mut manager = AppManager::new();
        let id = app_id("org.sorabbyngo.unknown");

        assert!(matches!(
            manager.initialize_app(&id),
            Err(AppManagerError::UnknownApp(_))
        ));
    }

    #[test]
    fn declared_capabilities_are_not_automatically_granted() {
        let mut manager = AppManager::new();
        manager.register(manifest()).unwrap();

        let id = app_id("org.sorabbyngo.manager-test");
        manager.initialize_app(&id).unwrap();

        let runtime = manager.runtime(&id).unwrap();
        assert!(runtime
            .permissions()
            .declared()
            .contains(Capability::Network));
        assert!(!runtime.permissions().is_granted(Capability::Network));
    }

    #[cfg(unix)]
    #[test]
    fn running_process_blocks_removal_until_reaped() {
        use std::{
            fs,
            os::unix::fs::PermissionsExt,
            thread,
            time::{Duration, Instant},
        };

        use crate::manifest::LaunchMetadata;

        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "vanta-manager-process-test-{}-{unique}",
            std::process::id()
        ));
        let executable_dir = root.join("bin");
        fs::create_dir_all(&executable_dir).unwrap();

        let executable = executable_dir.join("app");
        fs::write(
            &executable,
            "#!/bin/sh\ntrap \"\" TERM\nexec /bin/sleep \"$1\"\n",
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();

        let app_id = app_id("org.sorabbyngo.manager-test");
        let manifest = AppManifest {
            schema_version: 2,
            id: app_id.to_string(),
            name: "Manager Process Test".to_owned(),
            version: "1.0.0".to_owned(),
            summary: "Manager child-process lifecycle test".to_owned(),
            capabilities: vec![],
            categories: vec![],
            launch: Some(LaunchMetadata {
                command: None,
                executable: Some("bin/app".to_owned()),
                args: vec!["30".to_owned()],
            }),
        };

        let mut manager = AppManager::new();
        manager.register_discovered(manifest, root.clone()).unwrap();

        let started = manager.start_process(&app_id).unwrap();
        assert!(matches!(started.status, ProcessStatus::Running { .. }));

        assert!(matches!(
            manager.unregister_discovered_app(&app_id, &root),
            Err(AppManagerError::ManagedForRemoval(_))
        ));

        let stop_result = manager.stop_process(&app_id).unwrap();
        assert!(matches!(stop_result.status, ProcessStatus::Running { .. }));

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let info = manager.poll_process(&app_id).unwrap();
            let still_active = manager
                .active_process_ids()
                .iter()
                .any(|active_id| active_id == &app_id.to_string());

            if matches!(info.status, ProcessStatus::Exited { .. }) && !still_active {
                break;
            }

            assert!(
                Instant::now() < deadline,
                "child process group did not exit after SIGTERM and escalation"
            );
            thread::sleep(Duration::from_millis(10));
        }

        manager.unregister_discovered_app(&app_id, &root).unwrap();
        assert!(manager.registry().get(&app_id).is_none());

        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn descendant_process_blocks_removal_after_application_exits() {
        use std::{
            fs,
            os::unix::fs::PermissionsExt,
            thread,
            time::{Duration, Instant},
        };

        use crate::manifest::LaunchMetadata;

        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "vanta-manager-descendant-test-{}-{unique}",
            std::process::id()
        ));
        let executable_dir = root.join("bin");
        fs::create_dir_all(&executable_dir).unwrap();

        let executable = executable_dir.join("app");
        fs::write(&executable, "#!/bin/sh\nsleep 30 &\nexit 0\n").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();

        let app_id = app_id("org.sorabbyngo.manager-descendant-test");
        let manifest = AppManifest {
            schema_version: 2,
            id: app_id.to_string(),
            name: "Manager Descendant Test".to_owned(),
            version: "1.0.0".to_owned(),
            summary: "Manager descendant-process lifecycle test".to_owned(),
            capabilities: vec![],
            categories: vec![],
            launch: Some(LaunchMetadata {
                command: None,
                executable: Some("bin/app".to_owned()),
                args: vec![],
            }),
        };

        let mut manager = AppManager::new();
        manager.register_discovered(manifest, root.clone()).unwrap();
        manager.start_process(&app_id).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let info = manager.poll_process(&app_id).unwrap();
            if matches!(info.status, ProcessStatus::Exited { .. }) {
                break;
            }

            assert!(Instant::now() < deadline, "application leader did not exit");
            thread::sleep(Duration::from_millis(10));
        }

        let app_id_string = app_id.to_string();
        assert!(
            manager
                .active_process_ids()
                .iter()
                .any(|id| id == &app_id_string),
            "descendant process group should remain active after its leader exits"
        );
        assert!(matches!(
            manager.unregister_discovered_app(&app_id, &root),
            Err(AppManagerError::ManagedForRemoval(_))
        ));
        assert!(matches!(
            manager.start_process(&app_id),
            Err(AppManagerError::Process(ProcessError::AlreadyRunning(_)))
        ));

        manager.stop_process(&app_id).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            manager.poll_process(&app_id).unwrap();
            let still_active = manager
                .active_process_ids()
                .iter()
                .any(|id| id == &app_id_string);

            if !still_active {
                break;
            }

            assert!(
                Instant::now() < deadline,
                "descendant process group remained active after SIGTERM"
            );
            thread::sleep(Duration::from_millis(10));
        }

        manager.unregister_discovered_app(&app_id, &root).unwrap();
        assert!(manager.registry().get(&app_id).is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
