use std::fmt;
use std::io::{Read, Seek};
use std::path::PathBuf;

use vanta_app_core::manager::{AppManager, AppManagerError};

use crate::{
    install_to, uninstall_to, InstallError, InstalledPackage, PackageLimits,
};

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
        registration: AppManagerError,
        rollback: InstallError,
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

        match manager.register_discovered(
            installed.manifest.clone(),
            installed.install_path.clone(),
        ) {
            Ok(()) => Ok(installed),
            Err(registration) => match uninstall_to(&installed.app_id, &self.install_root) {
                Ok(()) => Err(AppInstallError::Registration(registration)),
                Err(rollback) => Err(AppInstallError::Rollback {
                    registration,
                    rollback,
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
        assert_eq!(manager.registry().get(&app_id()).unwrap().name, "Coordinator Test");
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

        let result =
            installer.install_and_register(Cursor::new(create_tar()), &mut manager);

        assert!(matches!(
            result,
            Err(AppInstallError::Registration(AppManagerError::Registry(
                vanta_app_core::registry::RegistryError::Duplicate(id)
            )))
                if id == APP_ID
        ));
        assert_eq!(manager.registry().len(), 1);
        assert!(!root.join(APP_ID).exists(), "failed registration must roll back the installation");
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

        let result =
            installer.install_and_register(Cursor::new(create_tar()), &mut manager);

        assert!(matches!(
            result,
            Err(AppInstallError::Install(InstallError::AlreadyInstalled(_)))
        ));
        assert_eq!(
            fs::read(destination.join("preserve.txt")).unwrap(),
            b"keep"
        );
        assert!(manager.registry().is_empty());

        fs::remove_dir_all(root).unwrap();
    }
}
