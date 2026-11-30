//! [`DriverRegistry`]: from a configured driver kind to a driver.
//!
//! Config names a driver with a string (`driver = "codex"`). The server
//! registers every driver it was built with at start-up and looks the
//! configured string up here, so no code outside a driver ever compares a
//! driver name. This is the sanctioned way from a config string to a driver
//! (AGENTS.md rule 3).

use std::collections::BTreeMap;
use std::sync::Arc;

use ac_protocol::DriverKind;
use ac_protocol::driver::DriverDescriptor;

use crate::driver::Driver;

/// Why a registry operation failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    /// A driver is already registered under this kind.
    #[error("a driver is already registered as `{kind}`")]
    Duplicate {
        /// The kind.
        kind: String,
    },
    /// No driver is registered under this kind.
    #[error("unknown driver `{kind}` (known: {})", known.join(", "))]
    Unknown {
        /// The kind asked for.
        kind: String,
        /// Every registered kind, sorted.
        known: Vec<String>,
    },
}

/// Maps driver kinds to drivers. Cheap to clone (drivers are shared).
#[derive(Clone, Default)]
pub struct DriverRegistry {
    drivers: BTreeMap<String, Arc<dyn Driver>>,
}

impl std::fmt::Debug for DriverRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriverRegistry")
            .field("kinds", &self.drivers.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl DriverRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a driver under the kind its descriptor names.
    pub fn register(&mut self, driver: Arc<dyn Driver>) -> Result<(), RegistryError> {
        let kind = driver.descriptor().kind;
        self.register_as(kind, driver)
    }

    /// Registers a driver under an explicit kind, for a driver that serves
    /// several kinds (for example an out-of-process host serving each
    /// configured bridge under its own kind).
    pub fn register_as(
        &mut self,
        kind: impl Into<DriverKind>,
        driver: Arc<dyn Driver>,
    ) -> Result<(), RegistryError> {
        let kind: DriverKind = kind.into();
        if self.drivers.contains_key(kind.as_str()) {
            return Err(RegistryError::Duplicate { kind: kind.0 });
        }
        self.drivers.insert(kind.0, driver);
        Ok(())
    }

    /// Builder form of [`DriverRegistry::register`].
    pub fn with(mut self, driver: Arc<dyn Driver>) -> Result<Self, RegistryError> {
        self.register(driver)?;
        Ok(self)
    }

    /// The driver registered under `kind`, if any.
    pub fn get(&self, kind: &str) -> Option<Arc<dyn Driver>> {
        self.drivers.get(kind).cloned()
    }

    /// The driver registered under `kind`, or [`RegistryError::Unknown`]
    /// listing the known kinds (for a config error message).
    pub fn resolve(&self, kind: &str) -> Result<Arc<dyn Driver>, RegistryError> {
        self.get(kind).ok_or_else(|| RegistryError::Unknown {
            kind: kind.to_owned(),
            known: self.drivers.keys().cloned().collect(),
        })
    }

    /// Every registered kind, sorted.
    pub fn kinds(&self) -> impl Iterator<Item = DriverKind> + '_ {
        self.drivers.keys().map(|k| DriverKind(k.clone()))
    }

    /// The descriptor of every registered driver, sorted by kind.
    pub fn descriptors(&self) -> Vec<DriverDescriptor> {
        self.drivers.values().map(|d| d.descriptor()).collect()
    }

    /// True when nothing is registered.
    pub fn is_empty(&self) -> bool {
        self.drivers.is_empty()
    }
}
