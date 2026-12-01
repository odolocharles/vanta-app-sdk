use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex};

/// Capabilities an application may request from the platform.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Capability {
    FilesystemRead,
    FilesystemWrite,
    Network,
    Notifications,
    SystemIntegration,
}

/// Immutable collection of capabilities declared by an application.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CapabilitySet {
    capabilities: BTreeSet<Capability>,
}

impl CapabilitySet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, capability: Capability) -> bool {
        self.capabilities.insert(capability)
    }

    pub fn contains(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    pub fn iter(&self) -> impl Iterator<Item = Capability> + '_ {
        self.capabilities.iter().copied()
    }

    pub fn len(&self) -> usize {
        self.capabilities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.capabilities.is_empty()
    }
}

impl FromIterator<Capability> for CapabilitySet {
    fn from_iter<T: IntoIterator<Item = Capability>>(iter: T) -> Self {
        Self {
            capabilities: iter.into_iter().collect(),
        }
    }
}

#[derive(Default)]
struct PermissionState {
    granted: BTreeSet<Capability>,
}

/// Cloneable permission manager with shared grant state.
#[derive(Clone, Default)]
pub struct PermissionManager {
    declared: Arc<CapabilitySet>,
    granted: Arc<Mutex<PermissionState>>,
}

impl fmt::Debug for PermissionManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PermissionManager")
            .field("declared", &self.declared)
            .field("granted_count", &self.granted_count())
            .finish()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PermissionError {
    Undeclared(Capability),
    NotGranted(Capability),
}

impl fmt::Display for PermissionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Undeclared(capability) => {
                write!(f, "capability not declared: {capability:?}")
            }
            Self::NotGranted(capability) => {
                write!(f, "capability not granted: {capability:?}")
            }
        }
    }
}

impl std::error::Error for PermissionError {}

impl PermissionManager {
    pub fn new(declared: CapabilitySet) -> Self {
        Self {
            declared: Arc::new(declared),
            granted: Arc::new(Mutex::new(PermissionState::default())),
        }
    }

    pub fn declared(&self) -> &CapabilitySet {
        &self.declared
    }

    /// Grant a capability only if the app declared it.
    pub fn grant(&self, capability: Capability) -> Result<(), PermissionError> {
        if !self.declared.contains(capability) {
            return Err(PermissionError::Undeclared(capability));
        }

        self.granted
            .lock()
            .expect("permission lock poisoned")
            .granted
            .insert(capability);

        Ok(())
    }

    pub fn revoke(&self, capability: Capability) -> bool {
        self.granted
            .lock()
            .expect("permission lock poisoned")
            .granted
            .remove(&capability)
    }

    pub fn is_granted(&self, capability: Capability) -> bool {
        self.granted
            .lock()
            .expect("permission lock poisoned")
            .granted
            .contains(&capability)
    }

    /// Check whether the app is authorized for the requested capability.
    pub fn check(&self, capability: Capability) -> Result<(), PermissionError> {
        if !self.declared.contains(capability) {
            return Err(PermissionError::Undeclared(capability));
        }

        if !self.is_granted(capability) {
            return Err(PermissionError::NotGranted(capability));
        }

        Ok(())
    }

    pub fn granted_count(&self) -> usize {
        self.granted
            .lock()
            .expect("permission lock poisoned")
            .granted
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manager() -> PermissionManager {
        PermissionManager::new(CapabilitySet::from_iter([
            Capability::FilesystemRead,
            Capability::Network,
        ]))
    }

    #[test]
    fn declared_capabilities_are_not_automatically_granted() {
        let manager = manager();

        assert!(manager.declared().contains(Capability::FilesystemRead));
        assert!(!manager.is_granted(Capability::FilesystemRead));
        assert_eq!(
            manager.check(Capability::FilesystemRead),
            Err(PermissionError::NotGranted(Capability::FilesystemRead))
        );
    }

    #[test]
    fn undeclared_capability_cannot_be_granted() {
        let manager = manager();

        assert_eq!(
            manager.grant(Capability::Notifications),
            Err(PermissionError::Undeclared(Capability::Notifications))
        );
    }

    #[test]
    fn grant_authorizes_declared_capability() {
        let manager = manager();

        manager.grant(Capability::Network).unwrap();
        assert!(manager.is_granted(Capability::Network));
        assert!(manager.check(Capability::Network).is_ok());
    }

    #[test]
    fn revoke_removes_authorization() {
        let manager = manager();

        manager.grant(Capability::Network).unwrap();
        assert!(manager.revoke(Capability::Network));
        assert!(!manager.revoke(Capability::Network));

        assert_eq!(
            manager.check(Capability::Network),
            Err(PermissionError::NotGranted(Capability::Network))
        );
    }

    #[test]
    fn cloned_manager_shares_grant_state() {
        let manager = manager();
        let cloned = manager.clone();

        cloned.grant(Capability::FilesystemRead).unwrap();
        assert!(manager.is_granted(Capability::FilesystemRead));

        manager.revoke(Capability::FilesystemRead);
        assert!(!cloned.is_granted(Capability::FilesystemRead));
    }

    #[test]
    fn grants_are_isolated_per_manager() {
        let first = manager();
        let second = manager();

        first.grant(Capability::Network).unwrap();
        assert!(!second.is_granted(Capability::Network));
    }
}
