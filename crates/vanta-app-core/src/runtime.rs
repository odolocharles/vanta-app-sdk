use crate::AppContext;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppConfig {
    pub log_level: LogLevel,
    pub shutdown_timeout: Duration,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            log_level: LogLevel::Info,
            shutdown_timeout: Duration::from_secs(10),
        }
    }
}

impl AppConfig {
    /// Load this application's configuration, falling back to defaults
    /// when no configuration file exists.
    pub fn load_for_app(
        app_id: &crate::AppId,
    ) -> Result<Self, crate::config_store::ConfigStoreError> {
        crate::config_store::load(app_id)
    }

    /// Validate and persist this application's configuration.
    pub fn save_for_app(
        &self,
        app_id: &crate::AppId,
    ) -> Result<(), crate::config_store::ConfigStoreError> {
        crate::config_store::save(app_id, self)
    }

    pub fn validate(&self) -> Result<(), RuntimeError> {
        if self.shutdown_timeout.is_zero() {
            return Err(RuntimeError::InvalidConfig(
                "shutdown timeout must be greater than zero".into(),
            ));
        }

        if self.shutdown_timeout > Duration::from_secs(60) {
            return Err(RuntimeError::InvalidConfig(
                "shutdown timeout cannot exceed 60 seconds".into(),
            ));
        }

        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeState {
    Created,
    Initialized,
    Active,
    Shutdown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RuntimeError {
    InvalidConfig(String),
    InvalidTransition {
        from: RuntimeState,
        to: RuntimeState,
    },
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig(message) => write!(f, "invalid runtime configuration: {message}"),
            Self::InvalidTransition { from, to } => {
                write!(f, "invalid runtime transition: {from:?} -> {to:?}")
            }
        }
    }
}

impl std::error::Error for RuntimeError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LogRecord {
    pub app_id: String,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct AppLogger {
    app_id: String,
    configured_level: LogLevel,
}

impl AppLogger {
    pub fn new(app_id: impl Into<String>, configured_level: LogLevel) -> Self {
        Self {
            app_id: app_id.into(),
            configured_level,
        }
    }

    pub fn log(&self, level: LogLevel, message: impl Into<String>) -> Option<LogRecord> {
        if level > self.configured_level {
            return None;
        }

        let record = LogRecord {
            app_id: self.app_id.clone(),
            level,
            message: message.into(),
        };

        eprintln!(
            "[{:?}] [{}] {}",
            record.level, record.app_id, record.message
        );

        Some(record)
    }

    pub fn error(&self, message: impl Into<String>) -> Option<LogRecord> {
        self.log(LogLevel::Error, message)
    }

    pub fn warn(&self, message: impl Into<String>) -> Option<LogRecord> {
        self.log(LogLevel::Warn, message)
    }

    pub fn info(&self, message: impl Into<String>) -> Option<LogRecord> {
        self.log(LogLevel::Info, message)
    }

    pub fn debug(&self, message: impl Into<String>) -> Option<LogRecord> {
        self.log(LogLevel::Debug, message)
    }

    pub fn trace(&self, message: impl Into<String>) -> Option<LogRecord> {
        self.log(LogLevel::Trace, message)
    }
}

pub struct AppRuntime {
    context: AppContext,
    config: AppConfig,
    state: RuntimeState,
    logger: AppLogger,
}

impl AppRuntime {
    pub fn new(context: AppContext, config: AppConfig) -> Result<Self, RuntimeError> {
        config.validate()?;

        let logger = AppLogger::new(context.app_id().to_string(), config.log_level);

        Ok(Self {
            context,
            config,
            state: RuntimeState::Created,
            logger,
        })
    }

    pub fn initialize(&mut self) -> Result<(), RuntimeError> {
        self.transition(RuntimeState::Initialized)
    }

    pub fn activate(&mut self) -> Result<(), RuntimeError> {
        self.transition(RuntimeState::Active)
    }

    pub fn shutdown(&mut self) -> Result<(), RuntimeError> {
        self.transition(RuntimeState::Shutdown)
    }

    fn transition(&mut self, to: RuntimeState) -> Result<(), RuntimeError> {
        let valid = matches!(
            (self.state, to),
            (RuntimeState::Created, RuntimeState::Initialized)
                | (RuntimeState::Initialized, RuntimeState::Active)
                | (RuntimeState::Created, RuntimeState::Shutdown)
                | (RuntimeState::Initialized, RuntimeState::Shutdown)
                | (RuntimeState::Active, RuntimeState::Shutdown)
        );

        if !valid {
            return Err(RuntimeError::InvalidTransition {
                from: self.state,
                to,
            });
        }

        self.state = to;
        Ok(())
    }

    pub fn context(&self) -> &AppContext {
        &self.context
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn state(&self) -> RuntimeState {
        self.state
    }

    pub fn logger(&self) -> &AppLogger {
        &self.logger
    }

    /// Access the shared application event bus.
    pub fn events(&self) -> &crate::events::EventBus {
        self.context.events()
    }

    /// Access the application's permission manager.
    pub fn permissions(&self) -> &crate::permissions::PermissionManager {
        self.context.permissions()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppId, AppMetadata};

    fn runtime() -> AppRuntime {
        let id = AppId::new("org.sorabbyngo.runtime-test").unwrap();
        let metadata = AppMetadata::new(id, "Runtime Test", "1.0.0", "Runtime tests");
        AppRuntime::new(AppContext::new(metadata), AppConfig::default()).unwrap()
    }

    #[test]
    fn runtime_initializes_and_activates() {
        let mut runtime = runtime();

        assert_eq!(runtime.state(), RuntimeState::Created);
        runtime.initialize().unwrap();
        assert_eq!(runtime.state(), RuntimeState::Initialized);
        runtime.activate().unwrap();
        assert_eq!(runtime.state(), RuntimeState::Active);
    }

    #[test]
    fn runtime_shuts_down_from_active_state() {
        let mut runtime = runtime();
        runtime.initialize().unwrap();
        runtime.activate().unwrap();
        runtime.shutdown().unwrap();

        assert_eq!(runtime.state(), RuntimeState::Shutdown);
    }

    #[test]
    fn runtime_rejects_invalid_transitions() {
        let mut runtime = runtime();

        assert!(runtime.activate().is_err());
        assert!(runtime.shutdown().is_ok());
        assert!(runtime.initialize().is_err());
    }

    #[test]
    fn config_rejects_zero_timeout() {
        let config = AppConfig {
            shutdown_timeout: Duration::ZERO,
            ..AppConfig::default()
        };

        assert!(config.validate().is_err());
    }

    #[test]
    fn config_rejects_timeout_above_limit() {
        let config = AppConfig {
            shutdown_timeout: Duration::from_secs(61),
            ..AppConfig::default()
        };

        assert!(config.validate().is_err());
    }

    #[test]
    fn logger_respects_level_filter() {
        let logger = AppLogger::new("org.sorabbyngo.test", LogLevel::Warn);

        assert!(logger.info("filtered").is_none());

        let record = logger.warn("visible").unwrap();
        assert_eq!(record.app_id, "org.sorabbyngo.test");
        assert_eq!(record.level, LogLevel::Warn);
        assert_eq!(record.message, "visible");
    }

    #[test]
    fn runtime_exposes_context_and_config() {
        let runtime = runtime();

        assert_eq!(
            runtime.context().app_id().as_str(),
            "org.sorabbyngo.runtime-test"
        );
        assert_eq!(runtime.config().log_level, LogLevel::Info);
    }

    #[test]
    fn runtime_and_context_share_event_bus() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let context = runtime().context().clone();
        let runtime = AppRuntime::new(context.clone(), AppConfig::default()).unwrap();

        let received = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&received);

        context.events().subscribe::<usize, _>(move |event| {
            counter.store(*event, Ordering::SeqCst);
        });

        runtime.events().dispatch(99usize);
        assert_eq!(received.load(Ordering::SeqCst), 99);
    }
}
