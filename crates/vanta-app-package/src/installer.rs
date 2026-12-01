use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use tar::Archive;
use vanta_app_core::{manifest::AppManifest, AppId};

use crate::{inspect, validate_path, PackageError, PackageLimits};

static INSTALL_COUNTER: AtomicU64 = AtomicU64::new(0);

const INSTALL_LOCK: &str = ".vanta-install.lock";

#[derive(Clone, Debug)]
pub struct InstalledPackage {
    pub manifest: AppManifest,
    pub app_id: AppId,
    pub install_path: PathBuf,
}

#[derive(Debug)]
pub enum InstallError {
    Package(PackageError),
    Io(io::Error),
    AlreadyInstalled(PathBuf),
    NotInstalled(PathBuf),
    InstallationBusy(PathBuf),
    QuarantineRestore {
        original: PathBuf,
        quarantine: PathBuf,
        source: io::Error,
    },
    QuarantineCleanup {
        path: PathBuf,
        source: io::Error,
    },
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Package(error) => write!(f, "{error}"),
            Self::Io(error) => write!(f, "installation I/O error: {error}"),
            Self::AlreadyInstalled(path) => {
                write!(f, "application is already installed: {}", path.display())
            }
            Self::NotInstalled(path) => {
                write!(f, "application is not installed: {}", path.display())
            }
            Self::InstallationBusy(path) => {
                write!(
                    f,
                    "another installation is in progress in: {}",
                    path.display()
                )
            }
            Self::QuarantineRestore {
                original,
                quarantine,
                source,
            } => write!(
                f,
                "could not restore {} from quarantine {}: {source}",
                original.display(),
                quarantine.display()
            ),
            Self::QuarantineCleanup { path, source } => write!(
                f,
                "package is unregistered but quarantined cleanup failed at {}: {source}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for InstallError {}

impl From<PackageError> for InstallError {
    fn from(value: PackageError) -> Self {
        Self::Package(value)
    }
}

impl From<io::Error> for InstallError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

struct DirectoryGuard {
    path: PathBuf,
    active: bool,
}

impl DirectoryGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, active: true }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for DirectoryGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

struct LockGuard {
    path: PathBuf,
    _file: File,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn data_root() -> Result<PathBuf, InstallError> {
    if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        if !path.is_empty() {
            return Ok(PathBuf::from(path).join("sorabbyngo").join("apps"));
        }
    }

    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;

    Ok(PathBuf::from(home)
        .join(".local")
        .join("share")
        .join("sorabbyngo")
        .join("apps"))
}

fn acquire_install_lock(root: &Path) -> Result<LockGuard, InstallError> {
    let path = root.join(INSTALL_LOCK);

    let file = match OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(InstallError::InstallationBusy(root.to_path_buf()));
        }
        Err(error) => return Err(error.into()),
    };

    Ok(LockGuard { path, _file: file })
}

/// A package directory temporarily moved aside while its registry entry is removed.
/// The installation lock remains held until this handle is restored or finalized.
pub(crate) struct QuarantinedInstall {
    root: PathBuf,
    original: PathBuf,
    quarantine: PathBuf,
    _lock: LockGuard,
}

impl QuarantinedInstall {
    pub(crate) fn restore(self) -> Result<(), InstallError> {
        fs::rename(&self.quarantine, &self.original).map_err(|source| {
            InstallError::QuarantineRestore {
                original: self.original.clone(),
                quarantine: self.quarantine.clone(),
                source,
            }
        })?;
        let _ = File::open(&self.root).and_then(|directory| directory.sync_all());
        Ok(())
    }

    pub(crate) fn finalize(self) -> Result<(), InstallError> {
        fs::remove_dir_all(&self.quarantine).map_err(|source| InstallError::QuarantineCleanup {
            path: self.quarantine.clone(),
            source,
        })?;
        let _ = File::open(&self.root).and_then(|directory| directory.sync_all());
        Ok(())
    }
}

pub(crate) fn begin_uninstall_to(
    app_id: &AppId,
    install_root: impl AsRef<Path>,
) -> Result<QuarantinedInstall, InstallError> {
    let root = install_root.as_ref();

    let root_metadata = fs::symlink_metadata(root).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            InstallError::NotInstalled(root.join(app_id.as_str()))
        } else {
            InstallError::Io(error)
        }
    })?;

    if !root_metadata.is_dir() || root_metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "installation root is not a directory",
        )
        .into());
    }

    let lock = acquire_install_lock(root)?;
    let original = root.join(app_id.as_str());
    let metadata = fs::symlink_metadata(&original).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            InstallError::NotInstalled(original.clone())
        } else {
            InstallError::Io(error)
        }
    })?;

    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "installation target is not a real directory",
        )
        .into());
    }

    let counter = INSTALL_COUNTER.fetch_add(1, Ordering::Relaxed);
    let quarantine = root.join(format!(".vanta-uninstall-{}-{counter}", std::process::id()));

    match fs::symlink_metadata(&quarantine) {
        Ok(_) => return Err(InstallError::AlreadyInstalled(quarantine)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    fs::rename(&original, &quarantine)?;

    Ok(QuarantinedInstall {
        root: root.to_path_buf(),
        original,
        quarantine,
        _lock: lock,
    })
}

fn create_staging_directory(root: &Path) -> Result<PathBuf, InstallError> {
    for _ in 0..32 {
        let counter = INSTALL_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!(".vanta-staging-{}-{counter}", std::process::id()));

        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }

    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "unable to allocate a unique staging directory",
    )
    .into())
}

/// Install a package under the user's XDG data directory.
pub fn install<R: Read + Seek>(
    reader: R,
    limits: &PackageLimits,
) -> Result<InstalledPackage, InstallError> {
    install_to(reader, data_root()?, limits)
}

/// Install a package under an explicit application root.
///
/// The installation root must be trusted and must not be writable by
/// untrusted concurrent processes.
pub fn install_to<R: Read + Seek>(
    mut reader: R,
    install_root: impl AsRef<Path>,
    limits: &PackageLimits,
) -> Result<InstalledPackage, InstallError> {
    let inspected = inspect(&mut reader, limits)?;
    let app_id = inspected
        .manifest
        .app_id()
        .map_err(|error| PackageError::InvalidManifest(error.to_string()))?;

    reader.seek(SeekFrom::Start(0))?;

    let root = install_root.as_ref();
    fs::create_dir_all(root)?;

    let _lock = acquire_install_lock(root)?;

    let destination = root.join(app_id.as_str());
    if destination.exists() {
        return Err(InstallError::AlreadyInstalled(destination));
    }

    let staging_path = create_staging_directory(root)?;
    let mut staging = DirectoryGuard::new(staging_path.clone());

    extract_verified(
        &mut reader,
        &staging_path,
        &inspected.entries,
        &inspected.manifest,
        limits,
    )?;

    #[cfg(unix)]
    normalize_directory_permissions(&staging_path)?;

    File::open(&staging_path)?.sync_all()?;

    // The staging directory is inside the installation root, so publication
    // stays on the same filesystem.
    fs::rename(&staging_path, &destination)?;
    staging.disarm();

    // Publication has succeeded. Directory sync is best-effort because
    // reporting failure here would imply installation failed when it did not.
    let _ = File::open(root).and_then(|directory| directory.sync_all());

    Ok(InstalledPackage {
        manifest: inspected.manifest,
        app_id,
        install_path: destination,
    })
}

/// Uninstall an application from the user's XDG data directory.
pub fn uninstall(app_id: &AppId) -> Result<(), InstallError> {
    uninstall_to(app_id, data_root()?)
}

/// Uninstall an application from an explicit installation root.
///
/// The installation root must be trusted and must not be writable by
/// untrusted concurrent processes.
pub fn uninstall_to(app_id: &AppId, install_root: impl AsRef<Path>) -> Result<(), InstallError> {
    let root = install_root.as_ref();

    let root_metadata = fs::symlink_metadata(root).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            InstallError::NotInstalled(root.join(app_id.as_str()))
        } else {
            InstallError::Io(error)
        }
    })?;

    if !root_metadata.is_dir() || root_metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "installation root is not a directory",
        )
        .into());
    }

    let _lock = acquire_install_lock(root)?;
    let destination = root.join(app_id.as_str());

    let metadata = match fs::symlink_metadata(&destination) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(InstallError::NotInstalled(destination));
        }
        Err(error) => return Err(error.into()),
    };

    // Refuse symlinks and non-directory targets.
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "installation target is not a real directory",
        )
        .into());
    }

    fs::remove_dir_all(&destination)?;

    // Removal succeeded; directory sync is best-effort.
    let _ = File::open(root).and_then(|directory| directory.sync_all());

    Ok(())
}

#[cfg(unix)]
fn normalize_directory_permissions(root: &Path) -> io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;

        if file_type.is_dir() {
            normalize_directory_permissions(&path)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
    }

    fs::set_permissions(root, fs::Permissions::from_mode(0o755))
}

fn extract_verified<R: Read>(
    reader: R,
    staging_root: &Path,
    expected_entries: &[crate::PackageEntry],
    expected_manifest: &AppManifest,
    limits: &PackageLimits,
) -> Result<(), InstallError> {
    let mut archive = Archive::new(reader);
    let entries = archive
        .entries()
        .map_err(|error| PackageError::Archive(error.to_string()))?;

    let mut count = 0usize;
    let mut total_size = 0u64;
    let mut extracted_manifest = None;

    for entry_result in entries {
        if count >= limits.max_entries {
            return Err(PackageError::TooManyEntries.into());
        }

        let entry = entry_result.map_err(|error| PackageError::Archive(error.to_string()))?;

        let path = entry
            .path()
            .map_err(|error| PackageError::Archive(error.to_string()))?;
        let safe_path = validate_path(&path)?;
        let entry_type = entry.header().entry_type();
        let is_directory = entry_type.is_dir();
        let archive_mode = entry
            .header()
            .mode()
            .map_err(|error| PackageError::Archive(error.to_string()))?;

        if !is_directory && !entry_type.is_file() {
            return Err(PackageError::UnsupportedEntry(safe_path).into());
        }

        let expected = expected_entries
            .get(count)
            .ok_or_else(|| PackageError::InvalidPath(safe_path.clone()))?;

        let size = if is_directory { 0 } else { entry.size() };

        if expected.path != safe_path
            || expected.is_directory != is_directory
            || expected.size != size
        {
            return Err(PackageError::InvalidPath(safe_path).into());
        }

        if size > limits.max_file_size {
            return Err(PackageError::FileTooLarge(safe_path).into());
        }

        total_size = total_size
            .checked_add(size)
            .ok_or(PackageError::PackageTooLarge)?;

        if total_size > limits.max_total_size {
            return Err(PackageError::PackageTooLarge.into());
        }

        let is_manifest = safe_path == "vanta-app.toml";
        if is_manifest {
            if is_directory {
                return Err(PackageError::UnsupportedEntry(safe_path).into());
            }
            if size > limits.max_manifest_size {
                return Err(PackageError::FileTooLarge(safe_path).into());
            }
        }

        let destination = staging_root.join(&safe_path);

        if is_directory {
            fs::create_dir_all(&destination)?;
        } else {
            let parent = destination
                .parent()
                .ok_or_else(|| PackageError::InvalidPath(safe_path.clone()))?;

            fs::create_dir_all(parent)?;

            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&destination)?;

            if is_manifest {
                let capacity = usize::try_from(size)
                    .map_err(|_| PackageError::FileTooLarge(safe_path.clone()))?;
                let mut content = Vec::new();
                content
                    .try_reserve_exact(capacity)
                    .map_err(|_| PackageError::AllocationFailed)?;

                let read = entry
                    .take(size)
                    .read_to_end(&mut content)
                    .map_err(|error| PackageError::Archive(error.to_string()))?;

                if read as u64 != size {
                    return Err(PackageError::Archive(format!(
                        "truncated archive entry: {safe_path}"
                    ))
                    .into());
                }

                let manifest_text = String::from_utf8(content.clone())
                    .map_err(|error| PackageError::InvalidManifest(error.to_string()))?;
                let manifest = AppManifest::parse(&manifest_text)
                    .map_err(|error| PackageError::InvalidManifest(error.to_string()))?;

                if &manifest != expected_manifest {
                    return Err(PackageError::InvalidManifest(
                        "manifest changed between inspection and extraction".to_owned(),
                    )
                    .into());
                }

                output.write_all(&content)?;
                extracted_manifest = Some(manifest);
            } else {
                let copied = io::copy(&mut entry.take(size), &mut output)?;

                if copied != size {
                    return Err(PackageError::Archive(format!(
                        "truncated archive entry: {safe_path}"
                    ))
                    .into());
                }
            }

            output.sync_all()?;
            drop(output);

            #[cfg(unix)]
            {
                // Normalize permissions while preserving executable intent.
                // Executable payloads become 0o755; other files become 0o644.
                let is_executable = !is_manifest && (archive_mode & 0o111 != 0);
                let final_mode = if is_executable { 0o755 } else { 0o644 };
                fs::set_permissions(&destination, fs::Permissions::from_mode(final_mode))?;
            }
        }

        count += 1;
    }

    if count != expected_entries.len() {
        return Err(PackageError::Archive(
            "archive entry count changed between inspection and extraction".to_owned(),
        )
        .into());
    }

    if extracted_manifest.is_none() {
        return Err(PackageError::MissingManifest.into());
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    const MANIFEST: &[u8] = br#"
schema_version = 1
id = "org.sorabbyngo.installer-test"
name = "Installer Test"
version = "1.0.0"
summary = "Installer test application"
"#;

    fn create_tar(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let entries: Vec<_> = entries
            .iter()
            .map(|(name, content)| (*name, *content, 0o644))
            .collect();
        create_tar_with_modes(&entries)
    }

    fn create_tar_with_modes(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());

        for (name, content, mode) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(*mode);
            header.set_cksum();

            builder
                .append_data(&mut header, *name, Cursor::new(*content))
                .unwrap();
        }

        builder.into_inner().unwrap()
    }

    fn temporary_root() -> PathBuf {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "vanta-installer-test-{}-{counter}",
            std::process::id()
        ));

        fs::create_dir_all(&path).unwrap();
        path
    }

    struct FailAfterInspection {
        cursor: Cursor<Vec<u8>>,
        fail_reads: bool,
    }

    impl Read for FailAfterInspection {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.fail_reads {
                return Err(io::Error::other("injected extraction failure"));
            }

            self.cursor.read(buffer)
        }
    }

    impl Seek for FailAfterInspection {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            let result = self.cursor.seek(position)?;

            if matches!(position, SeekFrom::Start(0)) {
                self.fail_reads = true;
            }

            Ok(result)
        }
    }

    #[cfg(unix)]
    #[test]
    fn preserves_only_executable_bits_from_archive_files() {
        let root = temporary_root();
        let data = create_tar_with_modes(&[
            ("vanta-app.toml", MANIFEST, 0o777),
            ("bin/example-app", b"executable", 0o755),
            ("share/data.txt", b"data", 0o666),
        ]);

        let installed = install_to(Cursor::new(data), &root, &PackageLimits::default()).unwrap();

        let executable_mode = fs::metadata(installed.install_path.join("bin/example-app"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let data_mode = fs::metadata(installed.install_path.join("share/data.txt"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let manifest_mode = fs::metadata(installed.install_path.join("vanta-app.toml"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;

        assert_eq!(executable_mode, 0o755);
        assert_eq!(data_mode, 0o644);
        assert_eq!(manifest_mode, 0o644);

        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn normalizes_explicit_and_implicit_directory_permissions() {
        let root = temporary_root();

        let mut builder = tar::Builder::new(Vec::new());

        let mut directory = tar::Header::new_gnu();
        directory.set_entry_type(tar::EntryType::Directory);
        directory.set_size(0);
        directory.set_mode(0o700);
        directory.set_cksum();

        builder
            .append_data(&mut directory, "explicit/", Cursor::new([]))
            .unwrap();

        let mut manifest = tar::Header::new_gnu();
        manifest.set_size(MANIFEST.len() as u64);
        manifest.set_mode(0o644);
        manifest.set_cksum();

        builder
            .append_data(&mut manifest, "vanta-app.toml", Cursor::new(MANIFEST))
            .unwrap();

        let payload = b"nested payload";
        let mut file = tar::Header::new_gnu();
        file.set_size(payload.len() as u64);
        file.set_mode(0o644);
        file.set_cksum();

        builder
            .append_data(&mut file, "implicit/deep/payload.txt", Cursor::new(payload))
            .unwrap();

        let installed = install_to(
            Cursor::new(builder.into_inner().unwrap()),
            &root,
            &PackageLimits::default(),
        )
        .unwrap();

        for directory in [
            installed.install_path.clone(),
            installed.install_path.join("explicit"),
            installed.install_path.join("implicit"),
            installed.install_path.join("implicit/deep"),
        ] {
            let mode = fs::metadata(directory).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o755);
        }

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn installs_package_into_application_directory() {
        let root = temporary_root();
        let data = create_tar(&[
            ("vanta-app.toml", MANIFEST),
            ("assets/example.txt", b"installed content"),
        ]);

        let installed = install_to(Cursor::new(data), &root, &PackageLimits::default()).unwrap();

        assert_eq!(installed.app_id.as_str(), "org.sorabbyngo.installer-test");
        assert_eq!(
            installed.install_path,
            root.join("org.sorabbyngo.installer-test")
        );
        assert_eq!(
            fs::read(installed.install_path.join("assets/example.txt")).unwrap(),
            b"installed content"
        );
        assert!(installed.install_path.join("vanta-app.toml").is_file());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_to_overwrite_existing_installation() {
        let root = temporary_root();
        let destination = root.join("org.sorabbyngo.installer-test");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("preserve.txt"), b"keep").unwrap();

        let data = create_tar(&[("vanta-app.toml", MANIFEST)]);
        let result = install_to(Cursor::new(data), &root, &PackageLimits::default());

        assert!(matches!(result, Err(InstallError::AlreadyInstalled(_))));
        assert_eq!(fs::read(destination.join("preserve.txt")).unwrap(), b"keep");

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_extraction_cleans_staging_directory() {
        let root = temporary_root();
        let data = create_tar(&[
            ("vanta-app.toml", MANIFEST),
            ("assets/example.txt", b"payload"),
        ]);

        let reader = FailAfterInspection {
            cursor: Cursor::new(data),
            fail_reads: false,
        };

        let result = install_to(reader, &root, &PackageLimits::default());

        assert!(result.is_err());

        let remaining: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();

        assert!(
            remaining.is_empty(),
            "staging artifacts remain: {remaining:?}"
        );

        fs::remove_dir_all(root).unwrap();
    }
}
