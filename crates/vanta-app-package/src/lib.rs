use std::collections::BTreeMap;
use std::fmt;
use std::io::Read;
use std::path::{Component, Path};

use tar::Archive;
use vanta_app_core::manifest::AppManifest;

const MANIFEST_NAME: &str = "vanta-app.toml";

#[derive(Clone, Debug)]
pub struct PackageLimits {
    pub max_entries: usize,
    pub max_file_size: u64,
    pub max_total_size: u64,
    pub max_manifest_size: u64,
}

impl Default for PackageLimits {
    fn default() -> Self {
        Self {
            max_entries: 10_000,
            max_file_size: 256 * 1024 * 1024,
            max_total_size: 1024 * 1024 * 1024,
            max_manifest_size: 64 * 1024,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackageEntry {
    pub path: String,
    pub size: u64,
    pub is_directory: bool,
}

#[derive(Clone, Debug)]
pub struct InspectedPackage {
    pub manifest: AppManifest,
    pub entries: Vec<PackageEntry>,
    pub total_size: u64,
}

#[derive(Debug)]
pub enum PackageError {
    Archive(String),
    InvalidPath(String),
    UnsupportedEntry(String),
    TooManyEntries,
    FileTooLarge(String),
    PackageTooLarge,
    MissingManifest,
    AllocationFailed,
    InvalidManifest(String),
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Archive(message) => write!(f, "archive error: {message}"),
            Self::InvalidPath(path) => write!(f, "unsafe package path: {path}"),
            Self::UnsupportedEntry(path) => {
                write!(f, "unsupported archive entry: {path}")
            }
            Self::TooManyEntries => f.write_str("package contains too many entries"),
            Self::FileTooLarge(path) => write!(f, "package file exceeds size limit: {path}"),
            Self::PackageTooLarge => f.write_str("package exceeds total size limit"),
            Self::MissingManifest => f.write_str("package manifest is missing"),
            Self::AllocationFailed => f.write_str("unable to allocate manifest buffer"),
            Self::InvalidManifest(message) => write!(f, "invalid package manifest: {message}"),
        }
    }
}

impl std::error::Error for PackageError {}

fn validate_path(path: &Path) -> Result<String, PackageError> {
    if path.as_os_str().is_empty() {
        return Err(PackageError::InvalidPath(path.display().to_string()));
    }

    let mut normalized = Vec::new();

    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let value = part
                    .to_str()
                    .ok_or_else(|| PackageError::InvalidPath(path.display().to_string()))?;

                if value.contains('\\') || value.contains('\0') {
                    return Err(PackageError::InvalidPath(path.display().to_string()));
                }

                normalized.push(value.to_string());
            }
            _ => return Err(PackageError::InvalidPath(path.display().to_string())),
        }
    }

    if normalized.is_empty() {
        return Err(PackageError::InvalidPath(path.display().to_string()));
    }

    Ok(normalized.join("/"))
}

/// Inspect a TAR package without extracting or executing its contents.
pub fn inspect<R: Read>(
    reader: R,
    limits: &PackageLimits,
) -> Result<InspectedPackage, PackageError> {
    let mut archive = Archive::new(reader);
    let entries = archive
        .entries()
        .map_err(|error| PackageError::Archive(error.to_string()))?;

    let mut inventory = Vec::new();
    let mut path_index = BTreeMap::<String, bool>::new();
    let mut total_size = 0u64;
    let mut manifest_text = None;

    for entry_result in entries {
        let mut entry = entry_result.map_err(|error| PackageError::Archive(error.to_string()))?;

        if inventory.len() >= limits.max_entries {
            return Err(PackageError::TooManyEntries);
        }

        let path = entry
            .path()
            .map_err(|error| PackageError::Archive(error.to_string()))?;
        let safe_path = validate_path(&path)?;
        let entry_type = entry.header().entry_type();

        let is_directory = entry_type.is_dir();
        if !is_directory && !entry_type.is_file() {
            return Err(PackageError::UnsupportedEntry(safe_path));
        }

        if path_index.contains_key(&safe_path) {
            return Err(PackageError::InvalidPath(safe_path));
        }

        // Reject entries whose parent has already been declared as a file.
        let mut parent = Path::new(&safe_path).parent();
        while let Some(parent_path) = parent {
            if parent_path.as_os_str().is_empty() {
                break;
            }

            let parent_name = parent_path.to_string_lossy();
            if path_index
                .get(parent_name.as_ref())
                .is_some_and(|is_dir| !is_dir)
            {
                return Err(PackageError::InvalidPath(safe_path));
            }

            parent = parent_path.parent();
        }

        // Reject a file that conflicts with an existing descendant.
        if !is_directory {
            let prefix = format!("{safe_path}/");
            if path_index
                .range(prefix.clone()..)
                .next()
                .is_some_and(|(path, _)| path.starts_with(&prefix))
            {
                return Err(PackageError::InvalidPath(safe_path));
            }
        }

        let size = if is_directory { 0 } else { entry.size() };

        if size > limits.max_file_size {
            return Err(PackageError::FileTooLarge(safe_path));
        }

        total_size = total_size
            .checked_add(size)
            .ok_or(PackageError::PackageTooLarge)?;

        if total_size > limits.max_total_size {
            return Err(PackageError::PackageTooLarge);
        }

        if safe_path == MANIFEST_NAME {
            if is_directory {
                return Err(PackageError::UnsupportedEntry(safe_path));
            }

            if size > limits.max_manifest_size {
                return Err(PackageError::FileTooLarge(safe_path));
            }

            let capacity =
                usize::try_from(size).map_err(|_| PackageError::FileTooLarge(safe_path.clone()))?;
            let mut content = Vec::new();
            content
                .try_reserve_exact(capacity)
                .map_err(|_| PackageError::AllocationFailed)?;
            entry
                .read_to_end(&mut content)
                .map_err(|error| PackageError::Archive(error.to_string()))?;

            manifest_text = Some(
                String::from_utf8(content)
                    .map_err(|error| PackageError::InvalidManifest(error.to_string()))?,
            );
        }

        path_index.insert(safe_path.clone(), is_directory);
        inventory.push(PackageEntry {
            path: safe_path,
            size,
            is_directory,
        });
    }

    let manifest_text = manifest_text.ok_or(PackageError::MissingManifest)?;
    let manifest = AppManifest::parse(&manifest_text)
        .map_err(|error| PackageError::InvalidManifest(error.to_string()))?;

    Ok(InspectedPackage {
        manifest,
        entries: inventory,
        total_size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn create_tar(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());

        for (name, content) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();

            builder
                .append_data(&mut header, *name, Cursor::new(*content))
                .unwrap();
        }

        builder.into_inner().unwrap()
    }

    const MANIFEST: &[u8] = br#"
schema_version = 1
id = "org.sorabbyngo.example"
name = "Example App"
version = "0.1.0"
summary = "Example application"
"#;

    #[test]
    fn inspects_valid_package() {
        let data = create_tar(&[(MANIFEST_NAME, MANIFEST), ("src/main.rs", b"fn main() {}")]);

        let result = inspect(Cursor::new(data), &PackageLimits::default()).unwrap();

        assert_eq!(result.manifest.id, "org.sorabbyngo.example");
        assert_eq!(result.entries.len(), 2);
    }

    #[test]
    fn rejects_package_without_manifest() {
        let data = create_tar(&[("src/main.rs", b"fn main() {}")]);

        assert!(matches!(
            inspect(Cursor::new(data), &PackageLimits::default()),
            Err(PackageError::MissingManifest)
        ));
    }

    #[test]
    fn rejects_invalid_manifest() {
        let data = create_tar(&[(MANIFEST_NAME, b"invalid manifest")]);

        assert!(matches!(
            inspect(Cursor::new(data), &PackageLimits::default()),
            Err(PackageError::InvalidManifest(_))
        ));
    }

    #[test]
    fn rejects_excessive_entry_count() {
        let data = create_tar(&[(MANIFEST_NAME, MANIFEST), ("file.txt", b"content")]);

        let limits = PackageLimits {
            max_entries: 1,
            ..PackageLimits::default()
        };

        assert!(matches!(
            inspect(Cursor::new(data), &limits),
            Err(PackageError::TooManyEntries)
        ));
    }

    #[test]
    fn rejects_excessive_file_size() {
        let data = create_tar(&[(MANIFEST_NAME, MANIFEST), ("large.txt", b"123456")]);

        let limits = PackageLimits {
            max_file_size: 5,
            ..PackageLimits::default()
        };

        assert!(matches!(
            inspect(Cursor::new(data), &limits),
            Err(PackageError::FileTooLarge(_))
        ));
    }

    #[test]
    fn rejects_traversal_paths() {
        assert!(validate_path(Path::new("../outside")).is_err());
        assert!(validate_path(Path::new("/absolute/path")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_non_utf8_paths() {
        use std::os::unix::ffi::OsStrExt;

        let path = Path::new(std::ffi::OsStr::from_bytes(b"assets/invalid-\\xff"));
        assert!(matches!(
            validate_path(path),
            Err(PackageError::InvalidPath(_))
        ));
    }
    #[test]
    fn rejects_duplicate_paths() {
        let data = create_tar(&[
            (MANIFEST_NAME, MANIFEST),
            ("file.txt", b"first"),
            ("file.txt", b"second"),
        ]);

        assert!(matches!(
            inspect(Cursor::new(data), &PackageLimits::default()),
            Err(PackageError::InvalidPath(_))
        ));
    }

    #[test]
    fn rejects_file_parent_conflict() {
        let data = create_tar(&[
            (MANIFEST_NAME, MANIFEST),
            ("assets", b"file"),
            ("assets/icon.png", b"data"),
        ]);

        assert!(matches!(
            inspect(Cursor::new(data), &PackageLimits::default()),
            Err(PackageError::InvalidPath(_))
        ));
    }

    #[test]
    fn rejects_file_replacing_existing_directory_tree() {
        let data = create_tar(&[
            (MANIFEST_NAME, MANIFEST),
            ("assets/icon.png", b"data"),
            ("assets", b"file"),
        ]);

        assert!(matches!(
            inspect(Cursor::new(data), &PackageLimits::default()),
            Err(PackageError::InvalidPath(_))
        ));
    }
}

pub mod installer;
pub mod app_installer;

pub use installer::{install, install_to, uninstall, uninstall_to, InstallError, InstalledPackage};
pub use app_installer::{AppInstallError, AppInstaller};
