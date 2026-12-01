use std::{
    collections::BTreeMap,
    fmt, fs,
    path::{Component, Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant},
};

use crate::{manifest::LaunchSpec, registry::AppRegistry, AppId};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProcessStatus {
    Running { pid: u32 },
    Exited { code: Option<i32>, success: bool },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProcessInfo {
    pub app_id: String,
    pub status: ProcessStatus,
}

#[derive(Debug)]
pub enum ProcessError {
    UnknownApp(String),
    ManualRegistration(String),
    NoLaunchSpec(String),
    InvalidExecutablePath(String),
    ExecutableOutsidePackage(String),
    InvalidExecutable(String),
    AlreadyRunning(String),
    UnknownProcess(String),
    UnsupportedStop,
    Manifest(String),
    Io(String),
}

impl fmt::Display for ProcessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownApp(id) => write!(f, "application not registered: {id}"),
            Self::ManualRegistration(id) => {
                write!(f, "application is not filesystem-discovered: {id}")
            }
            Self::NoLaunchSpec(id) => write!(f, "application has no launch specification: {id}"),
            Self::InvalidExecutablePath(path) => {
                write!(f, "invalid relative executable path: {path}")
            }
            Self::ExecutableOutsidePackage(path) => {
                write!(f, "executable resolves outside package directory: {path}")
            }
            Self::InvalidExecutable(path) => {
                write!(
                    f,
                    "executable is missing, not a regular file, or not executable: {path}"
                )
            }
            Self::AlreadyRunning(id) => write!(f, "application process is already running: {id}"),
            Self::UnknownProcess(id) => write!(f, "application process is not supervised: {id}"),
            Self::UnsupportedStop => {
                write!(f, "graceful process stop is unsupported on this platform")
            }
            Self::Manifest(message) => write!(f, "manifest error: {message}"),
            Self::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ProcessError {}

struct ManagedProcess {
    child: Option<Child>,
    process_group: Option<i32>,
    termination_deadline: Option<Instant>,
    status: ProcessStatus,
}

const TERMINATION_GRACE_PERIOD: Duration = Duration::from_secs(3);

/// Supervises child processes launched from filesystem-discovered packages.
///
/// Launches use `Command` directly. Manifest values are never interpreted by a
/// shell. This supervisor does not provide an OS sandbox.
#[derive(Default)]
pub struct AppProcessSupervisor {
    processes: BTreeMap<String, ManagedProcess>,
}

impl AppProcessSupervisor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start_app(
        &mut self,
        registry: &AppRegistry,
        id: &AppId,
    ) -> Result<ProcessInfo, ProcessError> {
        let key = id.as_str().to_owned();

        if self.is_active(id) {
            return Err(ProcessError::AlreadyRunning(key));
        }

        let manifest = registry
            .get(id)
            .ok_or_else(|| ProcessError::UnknownApp(key.clone()))?;

        let source = registry
            .discovered_source(id)
            .ok_or_else(|| ProcessError::ManualRegistration(key.clone()))?;

        let spec = manifest
            .launch_spec()
            .map_err(|error| ProcessError::Manifest(error.to_string()))?
            .ok_or_else(|| ProcessError::NoLaunchSpec(key.clone()))?;

        let package_root =
            fs::canonicalize(source).map_err(|error| ProcessError::Io(error.to_string()))?;

        let executable = resolve_executable(&package_root, &spec)?;

        let mut command = Command::new(&executable);

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }

        let child = command
            .args(&spec.args)
            .current_dir(&package_root)
            .spawn()
            .map_err(|error| ProcessError::Io(error.to_string()))?;

        // process_group(0) makes the child the leader of a new process group.
        #[cfg(unix)]
        let process_group = Some(child.id() as i32);
        #[cfg(not(unix))]
        let process_group = None;

        let status = ProcessStatus::Running { pid: child.id() };

        self.processes.insert(
            key.clone(),
            ManagedProcess {
                child: Some(child),
                process_group,
                termination_deadline: None,
                status: status.clone(),
            },
        );

        Ok(ProcessInfo {
            app_id: key,
            status,
        })
    }

    /// Poll a child and reap it when it exits.
    /// The final exit status remains available after reaping.
    pub fn poll_app(&mut self, id: &AppId) -> Result<ProcessInfo, ProcessError> {
        let key = id.as_str();

        let process = self
            .processes
            .get_mut(key)
            .ok_or_else(|| ProcessError::UnknownProcess(key.to_owned()))?;

        let exit_status = match process.child.as_mut() {
            Some(child) => child
                .try_wait()
                .map_err(|error| ProcessError::Io(error.to_string()))?,
            None => None,
        };

        if let Some(exit) = exit_status {
            process.child.take();
            process.status = ProcessStatus::Exited {
                code: exit.code(),
                success: exit.success(),
            };
        }

        // The leader may exit before its descendants. Keep the app active
        // until its process group no longer exists.
        #[cfg(unix)]
        if let Some(group) = process.process_group {
            if !process_group_exists(group) {
                process.process_group = None;
                process.termination_deadline = None;
            } else if process
                .termination_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
            {
                // Escalate once after the grace period. Keep tracking the
                // group until a later poll confirms that it has disappeared.
                let result = unsafe { libc::kill(-group, libc::SIGKILL) };

                if result != 0 {
                    let error = std::io::Error::last_os_error();
                    if error.raw_os_error() != Some(libc::ESRCH) {
                        return Err(ProcessError::Io(error.to_string()));
                    }
                }
            }
        }

        Ok(ProcessInfo {
            app_id: key.to_owned(),
            status: process.status.clone(),
        })
    }

    /// Request graceful termination. The process must still be polled afterward
    /// to confirm exit and reap its child handle.
    pub fn stop_app(&mut self, id: &AppId) -> Result<ProcessInfo, ProcessError> {
        let info = self.poll_app(id)?;

        if !self.is_active(id) {
            return Ok(info);
        }

        #[cfg(unix)]
        {
            let group = self
                .processes
                .get(id.as_str())
                .and_then(|process| process.process_group)
                .ok_or_else(|| ProcessError::UnknownProcess(id.to_string()))?;

            // Negative PID targets the dedicated process group, not an
            // unrelated process. The group is created by this supervisor.
            let result = unsafe { libc::kill(-group, libc::SIGTERM) };

            if result != 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::ESRCH) {
                    return Err(ProcessError::Io(error.to_string()));
                }
            } else if let Some(process) = self.processes.get_mut(id.as_str()) {
                process
                    .termination_deadline
                    .get_or_insert_with(|| Instant::now() + TERMINATION_GRACE_PERIOD);
            }

            self.poll_app(id)
        }

        #[cfg(not(unix))]
        {
            Err(ProcessError::UnsupportedStop)
        }
    }

    /// Whether a child handle is still active and has not yet been reaped.
    pub fn is_active(&self, id: &AppId) -> bool {
        self.processes
            .get(id.as_str())
            .is_some_and(|process| process.child.is_some() || process.process_group.is_some())
    }

    pub fn active_ids(&self) -> Vec<String> {
        self.processes
            .iter()
            .filter(|(_, process)| process.child.is_some() || process.process_group.is_some())
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub fn status(&self, id: &AppId) -> Option<ProcessStatus> {
        self.processes
            .get(id.as_str())
            .map(|process| process.status.clone())
    }
}

#[cfg(unix)]
fn process_group_exists(group: i32) -> bool {
    // SAFETY: signal 0 checks existence/permission without delivering a signal.
    let result = unsafe { libc::kill(-group, 0) };

    if result == 0 {
        return true;
    }

    let error = std::io::Error::last_os_error();
    error.raw_os_error() != Some(libc::ESRCH)
}

fn resolve_executable(package_root: &Path, spec: &LaunchSpec) -> Result<PathBuf, ProcessError> {
    let relative = Path::new(&spec.executable);

    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || !relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(ProcessError::InvalidExecutablePath(spec.executable.clone()));
    }

    let candidate = package_root.join(relative);
    let executable = fs::canonicalize(&candidate)
        .map_err(|_| ProcessError::InvalidExecutable(spec.executable.clone()))?;

    if !executable.starts_with(package_root) {
        return Err(ProcessError::ExecutableOutsidePackage(
            spec.executable.clone(),
        ));
    }

    let metadata = fs::metadata(&executable)
        .map_err(|_| ProcessError::InvalidExecutable(spec.executable.clone()))?;

    if !metadata.is_file() {
        return Err(ProcessError::InvalidExecutable(spec.executable.clone()));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(ProcessError::InvalidExecutable(spec.executable.clone()));
        }
    }

    Ok(executable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_absolute_executable_paths() {
        let spec = LaunchSpec {
            executable: "/usr/bin/example".to_owned(),
            args: vec![],
        };

        assert!(matches!(
            resolve_executable(Path::new("/tmp/package"), &spec),
            Err(ProcessError::InvalidExecutablePath(_))
        ));
    }

    #[test]
    fn rejects_parent_directory_traversal() {
        let spec = LaunchSpec {
            executable: "bin/../../outside".to_owned(),
            args: vec![],
        };

        assert!(matches!(
            resolve_executable(Path::new("/tmp/package"), &spec),
            Err(ProcessError::InvalidExecutablePath(_))
        ));
    }

    #[test]
    fn rejects_empty_executable_paths() {
        let spec = LaunchSpec {
            executable: String::new(),
            args: vec![],
        };

        assert!(matches!(
            resolve_executable(Path::new("/tmp/package"), &spec),
            Err(ProcessError::InvalidExecutablePath(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_that_resolves_outside_package() {
        use std::{
            fs,
            os::unix::fs::{symlink, PermissionsExt},
        };

        let root =
            std::env::temp_dir().join(format!("vanta-process-symlink-test-{}", std::process::id()));
        let package = root.join("package");
        let bin = package.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&root).unwrap();

        let outside = root.join("outside");
        fs::write(&outside, b"not an executable").unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).unwrap();

        symlink(&outside, bin.join("app")).unwrap();

        let package_root = fs::canonicalize(&package).unwrap();
        let spec = LaunchSpec {
            executable: "bin/app".to_owned(),
            args: vec![],
        };

        assert!(matches!(
            resolve_executable(&package_root, &spec),
            Err(ProcessError::ExecutableOutsidePackage(_))
        ));

        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_non_executable_payload_file() {
        use std::{fs, os::unix::fs::PermissionsExt};

        let root =
            std::env::temp_dir().join(format!("vanta-process-mode-test-{}", std::process::id()));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();

        let executable = bin.join("app");
        fs::write(&executable, b"payload").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o644)).unwrap();

        let package_root = fs::canonicalize(&root).unwrap();
        let spec = LaunchSpec {
            executable: "bin/app".to_owned(),
            args: vec![],
        };

        assert!(matches!(
            resolve_executable(&package_root, &spec),
            Err(ProcessError::InvalidExecutable(_))
        ));

        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn accepts_executable_inside_package() {
        use std::{fs, os::unix::fs::PermissionsExt};

        let root =
            std::env::temp_dir().join(format!("vanta-process-valid-test-{}", std::process::id()));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();

        let executable = bin.join("app");
        fs::write(&executable, b"payload").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();

        let package_root = fs::canonicalize(&root).unwrap();
        let spec = LaunchSpec {
            executable: "bin/app".to_owned(),
            args: vec![],
        };

        assert_eq!(
            resolve_executable(&package_root, &spec).unwrap(),
            fs::canonicalize(executable).unwrap()
        );

        fs::remove_dir_all(root).unwrap();
    }
}
