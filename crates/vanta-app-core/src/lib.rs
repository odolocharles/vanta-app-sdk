pub mod config_store;
pub mod discovery;
pub mod events;
pub mod manager;
pub mod manifest;
pub mod permissions;
pub mod process;
pub mod registry;
pub mod runtime;

use std::fmt;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct AppId(String);

impl AppId {
    pub fn new(value: impl Into<String>) -> Result<Self, AppIdError> {
        let value = value.into();

        let valid = value.len() <= 255
            && value.split('.').count() >= 2
            && value.split('.').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    && !part.starts_with('-')
                    && !part.ends_with('-')
            });

        if valid {
            Ok(Self(value))
        } else {
            Err(AppIdError)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AppId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppIdError;

impl fmt::Display for AppIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid application ID")
    }
}

impl std::error::Error for AppIdError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppMetadata {
    pub id: AppId,
    pub name: String,
    pub version: String,
    pub summary: String,
}

impl AppMetadata {
    pub fn new(
        id: AppId,
        name: impl Into<String>,
        version: impl Into<String>,
        summary: impl Into<String>,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            version: version.into(),
            summary: summary.into(),
        }
    }
}

/// Shared application context for SDK modules.
#[derive(Clone, Debug)]
pub struct AppContext {
    metadata: AppMetadata,
    events: events::EventBus,
    permissions: permissions::PermissionManager,
}

impl PartialEq for AppContext {
    fn eq(&self, other: &Self) -> bool {
        self.metadata == other.metadata
    }
}

impl Eq for AppContext {}

impl AppContext {
    pub fn new(metadata: AppMetadata) -> Self {
        Self::with_capabilities(metadata, permissions::CapabilitySet::new())
    }

    /// Construct an application context with its declared capabilities.
    pub fn with_capabilities(metadata: AppMetadata, declared: permissions::CapabilitySet) -> Self {
        Self {
            metadata,
            events: events::EventBus::new(),
            permissions: permissions::PermissionManager::new(declared),
        }
    }

    pub fn metadata(&self) -> &AppMetadata {
        &self.metadata
    }

    pub fn app_id(&self) -> &AppId {
        &self.metadata.id
    }

    /// Shared typed event bus for application modules.
    pub fn events(&self) -> &events::EventBus {
        &self.events
    }

    /// Shared permission manager for this application context.
    pub fn permissions(&self) -> &permissions::PermissionManager {
        &self.permissions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_reverse_domain_id() {
        assert!(AppId::new("org.sorabbyngo.vanta-files").is_ok());
    }

    #[test]
    fn rejects_single_component_id() {
        assert!(AppId::new("vanta").is_err());
    }

    #[test]
    fn rejects_empty_components() {
        assert!(AppId::new("org..vanta").is_err());
    }

    #[test]
    fn rejects_uppercase_components() {
        assert!(AppId::new("org.sorabbyngo.VantaFiles").is_err());
    }

    #[test]
    fn rejects_hyphen_edges() {
        assert!(AppId::new("org.-vanta").is_err());
        assert!(AppId::new("org.vanta-").is_err());
    }

    #[test]
    fn app_context_exposes_metadata_and_id() {
        let id = AppId::new("org.sorabbyngo.vanta-files").unwrap();
        let metadata = AppMetadata::new(id, "Vanta Files", "1.0.0", "File manager");
        let context = AppContext::new(metadata);

        assert_eq!(context.app_id().as_str(), "org.sorabbyngo.vanta-files");
        assert_eq!(context.metadata().name, "Vanta Files");
        assert_eq!(context.metadata().version, "1.0.0");
        assert_eq!(context.metadata().summary, "File manager");
    }

    #[test]
    fn app_context_is_cloneable() {
        let id = AppId::new("org.sorabbyngo.vanta-files").unwrap();
        let metadata = AppMetadata::new(id, "Vanta Files", "1.0.0", "File manager");
        let context = AppContext::new(metadata);
        let cloned = context.clone();

        assert_eq!(context, cloned);
    }

    #[test]
    fn cloned_contexts_share_event_bus() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let id = AppId::new("org.sorabbyngo.context-events").unwrap();
        let context = AppContext::new(AppMetadata::new(
            id,
            "Context Events",
            "1.0.0",
            "Context event integration test",
        ));
        let cloned = context.clone();
        let received = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&received);

        cloned.events().subscribe::<usize, _>(move |event| {
            counter.store(*event, Ordering::SeqCst);
        });

        context.events().dispatch(42usize);
        assert_eq!(received.load(Ordering::SeqCst), 42);
    }
}
