use std::fmt;
use std::io::{Read, Seek};
use std::path::PathBuf;

use vanta_app_core::AppId;

use vanta_app_core::manager::{AppManager, AppManagerError};

use crate::installer::begin_uninstall_to;
use crate::{install_to, uninstall_to, InstallError, InstalledPackage, PackageLimits};

/// Coordinates package installation with application registry registration.
pub struct AppInstaller {
    install_root: PathBuf,
    limits: PackageLimits,
}

#[derive(Debug)]
pub enum AppInstallError {
    Install(InstallError),
    Registration(AppManagerError),
    Rollback {
        registration: Box<AppManagerError>,
        rollback: Box<InstallError>,
    },
    Unregistration(AppManagerError),
    Restore {
        unregistration: Box<AppManagerError>,
        restore: Box<InstallError>,
    },
}

impl fmt::Display for AppInstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Install(error) => write!(f, "application installation failed: {error}"),
            Self::Registration(error) => {
                write!(f, "application registration failed; installation rolled back: {error}")
            }
            Self::Rollback {
                registration,
                rollback,
            } => write!(
                f,
                "application registration failed: {registration}; rollback also failed: {rollback}"
            ),
            Self::Unregistration(error) => {
                write!(f, "application unregistration failed; package restored: {error}")
            }
            Self::Restore {
                unregistration,
                restore,
            } => write!(
                f,
                "application unregistration failed: {unregistration}; package restoration also failed: {restore}"
            ),
        }
    }
}

impl std::error::Error for AppInstallError {}

impl From<InstallError> for AppInstallError {
    fn from(error: InstallError) -> Self {
        Self::Install(error)
    }
}

impl AppInstaller {
    pub fn new(install_root: impl Into<PathBuf>, limits: PackageLimits) -> Self {
        Self {
            install_root: install_root.into(),
            limits,
        }
    }

    /// Unregister a discovered application and remove its installed package.
    ///
    /// The package is first moved into a quarantine directory while the
    /// installation lock is held. If the manager refuses unregistration,
    /// the package is restored. A cleanup error after successful
    /// unregistration is reported separately and includes the quarantine path.
    pub fn uninstall_and_unregister(
        &self,
        app_id: &AppId,
        manager: &mut AppManager,
    ) -> Result<(), AppInstallError> {
        let quarantined = begin_uninstall_to(app_id, &self.install_root)?;
        let expected_source = self.install_root.join(app_id.as_str());

        match manager.unregister_discovered_app(app_id, &expected_source) {
            Ok(_) => {
                quarantined.finalize()?;
                Ok(())
            }
            Err(unregistration) => match quarantined.restore() {
                Ok(()) => Err(AppInstallError::Unregistration(unregistration)),
                Err(restore) => Err(AppInstallError::Restore {
                    unregistration: Box::new(unregistration),
                    restore: Box::new(restore),
                }),
            },
        }
    }

    /// Install a package and register its manifest as filesystem-discovered.
    ///
    /// If registration fails, the newly installed package is removed. If that
    /// rollback also fails, both errors are returned.
    pub fn install_and_register<R: Read + Seek>(
        &self,
        reader: R,
        manager: &mut AppManager,
    ) -> Result<InstalledPackage, AppInstallError> {
        let installed = install_to(reader, &self.install_root, &self.limits)?;

        match manager
            .register_discovered(installed.manifest.clone(), installed.install_path.clone())
        {
            Ok(()) => Ok(installed),
            Err(registration) => match uninstall_to(&installed.app_id, &self.install_root) {
                Ok(()) => Err(AppInstallError::Registration(registration)),
                Err(rollback) => Err(AppInstallError::Rollback {
                    registration: Box::new(registration),
                    rollback: Box::new(rollback),
                }),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicU64, Ordering};
    use vanta_app_core::{manifest::AppManifest, AppId};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    #[cfg(unix)]
    struct ProcessTestCleanup {
        root: PathBuf,
        manager: AppManager,
        app_id: AppId,
    }

    #[cfg(unix)]
    impl Drop for ProcessTestCleanup {
        fn drop(&mut self) {
            use std::time::{Duration, Instant};
            use vanta_app_core::process::ProcessStatus;

            let is_active = |manager: &AppManager| {
                manager
                    .active_process_ids()
                    .iter()
                    .any(|id| id == self.app_id.as_str())
            };

            if is_active(&self.manager) {
                let _ = self.manager.stop_process(&self.app_id);
                let deadline = Instant::now() + Duration::from_secs(5);

                while Instant::now() < deadline {
                    match self.manager.poll_process(&self.app_id) {
                        Ok(info)
                            if matches!(info.status, ProcessStatus::Exited { .. })
                                && !is_active(&self.manager) =>
                        {
                            break;
                        }
                        Err(_) => break,
                        _ => std::thread::sleep(Duration::from_millis(20)),
                    }
                }
            }

            let _ = fs::remove_dir_all(&self.root);
        }
    }

    const APP_ID: &str = "org.sorabbyngo.coordinator-test";

    const MANIFEST: &[u8] = br#"
schema_version = 1
id = "org.sorabbyngo.coordinator-test"
name = "Coordinator Test"
version = "1.0.0"
summary = "Coordinator test application"
"#;

    fn create_tar() -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(MANIFEST.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "vanta-app.toml", Cursor::new(MANIFEST))
            .unwrap();
        builder.into_inner().unwrap()
    }

    #[cfg(unix)]
    fn create_launch_tar() -> Vec<u8> {
        const LAUNCH_MANIFEST: &[u8] = br#"
schema_version = 2
id = "org.sorabbyngo.coordinator-test"
name = "Coordinator Test"
version = "1.0.0"
summary = "Coordinator test application"

[launch]
executable = "bin/coordinator-test"
args = ["--desktop", "profile value"]
"#;
        const EXECUTABLE: &[u8] =
            b"#!/bin/sh\nprintf '%s\\n' \"$@\" > launch-args.txt\nwhile :; do sleep 1; done\n";

        let mut builder = tar::Builder::new(Vec::new());

        let mut manifest_header = tar::Header::new_gnu();
        manifest_header.set_size(LAUNCH_MANIFEST.len() as u64);
        manifest_header.set_mode(0o644);
        manifest_header.set_cksum();
        builder
            .append_data(
                &mut manifest_header,
                "vanta-app.toml",
                Cursor::new(LAUNCH_MANIFEST),
            )
            .unwrap();

        let mut executable_header = tar::Header::new_gnu();
        executable_header.set_size(EXECUTABLE.len() as u64);
        executable_header.set_mode(0o755);
        executable_header.set_cksum();
        builder
            .append_data(
                &mut executable_header,
                "bin/coordinator-test",
                Cursor::new(EXECUTABLE),
            )
            .unwrap();

        builder.into_inner().unwrap()
    }

    fn temporary_root() -> PathBuf {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "vanta-app-coordinator-test-{}-{counter}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn app_id() -> AppId {
        AppId::new(APP_ID).unwrap()
    }

    #[test]
    fn installs_and_registers_application() {
        let root = temporary_root();
        let installer = AppInstaller::new(&root, PackageLimits::default());
        let mut manager = AppManager::new();

        let installed = installer
            .install_and_register(Cursor::new(create_tar()), &mut manager)
            .unwrap();

        assert_eq!(manager.registry().len(), 1);
        assert_eq!(
            manager.registry().get(&app_id()).unwrap().name,
            "Coordinator Test"
        );
        assert_eq!(
            manager.registry().discovered_source(&app_id()),
            Some(&installed.install_path)
        );
        assert!(installed.install_path.join("vanta-app.toml").is_file());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rolls_back_installation_when_registration_fails() {
        let root = temporary_root();
        let installer = AppInstaller::new(&root, PackageLimits::default());
        let mut manager = AppManager::new();

        manager
            .register(AppManifest {
                schema_version: 1,
                id: APP_ID.to_owned(),
                name: "Existing Manual Entry".to_owned(),
                version: "1.0.0".to_owned(),
                summary: "Existing registration".to_owned(),
                capabilities: vec![],
                categories: vec![],
                launch: None,
            })
            .unwrap();

        let result = installer.install_and_register(Cursor::new(create_tar()), &mut manager);

        assert!(matches!(
            result,
            Err(AppInstallError::Registration(AppManagerError::Registry(
                vanta_app_core::registry::RegistryError::Duplicate(id)
            )))
                if id == APP_ID
        ));
        assert_eq!(manager.registry().len(), 1);
        assert!(
            !root.join(APP_ID).exists(),
            "failed registration must roll back the installation"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_to_replace_existing_installation() {
        let root = temporary_root();
        let destination = root.join(APP_ID);
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("preserve.txt"), b"keep").unwrap();

        let installer = AppInstaller::new(&root, PackageLimits::default());
        let mut manager = AppManager::new();

        let result = installer.install_and_register(Cursor::new(create_tar()), &mut manager);

        assert!(matches!(
            result,
            Err(AppInstallError::Install(InstallError::AlreadyInstalled(_)))
        ));
        assert_eq!(fs::read(destination.join("preserve.txt")).unwrap(), b"keep");
        assert!(manager.registry().is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn uninstalls_and_unregisters_discovered_application() {
        let root = temporary_root();
        let installer = AppInstaller::new(&root, PackageLimits::default());
        let mut manager = AppManager::new();

        installer
            .install_and_register(Cursor::new(create_tar()), &mut manager)
            .unwrap();

        installer
            .uninstall_and_unregister(&app_id(), &mut manager)
            .unwrap();

        assert!(manager.registry().is_empty());
        assert!(!root.join(APP_ID).exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn installs_launches_stops_and_uninstalls_application() {
        use std::time::{Duration, Instant};
        use vanta_app_core::process::ProcessStatus;

        let root = temporary_root();
        let installer = AppInstaller::new(&root, PackageLimits::default());
        let mut cleanup = ProcessTestCleanup {
            root,
            manager: AppManager::new(),
            app_id: app_id(),
        };

        let installed = installer
            .install_and_register(Cursor::new(create_launch_tar()), &mut cleanup.manager)
            .unwrap();

        let executable = installed.install_path.join("bin/coordinator-test");
        assert!(executable.is_file());

        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&executable).unwrap().permissions().mode() & 0o777,
            0o755
        );

        let started = cleanup.manager.start_process(&app_id()).unwrap();
        assert!(matches!(started.status, ProcessStatus::Running { .. }));

        let args_file = installed.install_path.join("launch-args.txt");
        let launch_deadline = Instant::now() + Duration::from_secs(5);
        while !args_file.exists() && Instant::now() < launch_deadline {
            std::thread::sleep(Duration::from_millis(20));
        }

        assert!(args_file.is_file(), "launched executable did not run");
        assert_eq!(
            fs::read_to_string(&args_file).unwrap(),
            "--desktop\nprofile value\n"
        );

        let uninstall_result = installer.uninstall_and_unregister(&app_id(), &mut cleanup.manager);
        assert!(matches!(
            uninstall_result,
            Err(AppInstallError::Unregistration(
                AppManagerError::ManagedForRemoval(id)
            )) if id == APP_ID
        ));
        assert!(installed.install_path.is_dir());
        assert!(cleanup.manager.registry().get(&app_id()).is_some());

        cleanup.manager.stop_process(&app_id()).unwrap();

        let stop_deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let info = cleanup.manager.poll_process(&app_id()).unwrap();
            let still_active = cleanup
                .manager
                .active_process_ids()
                .iter()
                .any(|id| id == APP_ID);

            if matches!(info.status, ProcessStatus::Exited { .. }) && !still_active {
                break;
            }

            assert!(
                Instant::now() < stop_deadline,
                "application process group did not stop"
            );
            std::thread::sleep(Duration::from_millis(20));
        }

        installer
            .uninstall_and_unregister(&app_id(), &mut cleanup.manager)
            .unwrap();

        assert!(cleanup.manager.registry().is_empty());
        assert!(!installed.install_path.exists());
    }

    #[test]
    fn restores_package_when_registration_is_manual() {
        let root = temporary_root();
        let installer = AppInstaller::new(&root, PackageLimits::default());
        let installed =
            crate::install_to(Cursor::new(create_tar()), &root, &PackageLimits::default()).unwrap();
        let mut manager = AppManager::new();

        manager.register(installed.manifest).unwrap();

        let result = installer.uninstall_and_unregister(&app_id(), &mut manager);

        assert!(matches!(
            result,
            Err(AppInstallError::Unregistration(AppManagerError::Registry(
                vanta_app_core::registry::RegistryError::NotDiscovered(_)
            )))
        ));
        assert!(root.join(APP_ID).is_dir());
        assert_eq!(manager.registry().len(), 1);
        assert!(manager.registry().discovered_source(&app_id()).is_none());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restores_package_when_application_runtime_is_managed() {
        let root = temporary_root();
        let installer = AppInstaller::new(&root, PackageLimits::default());
        let mut manager = AppManager::new();

        installer
            .install_and_register(Cursor::new(create_tar()), &mut manager)
            .unwrap();
        manager.initialize_app(&app_id()).unwrap();

        let result = installer.uninstall_and_unregister(&app_id(), &mut manager);

        assert!(matches!(
            result,
            Err(AppInstallError::Unregistration(
                AppManagerError::ManagedForRemoval(id)
            )) if id == APP_ID
        ));
        assert!(root.join(APP_ID).is_dir());
        assert!(manager.registry().get(&app_id()).is_some());
        assert!(manager.runtime(&app_id()).is_some());

        manager.shutdown_app(&app_id()).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
