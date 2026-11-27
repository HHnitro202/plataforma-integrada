//! Stateless eSocial processing and its shared data model.
pub mod consultation;
pub mod model;

#[cfg(feature = "processing")]
mod archive;
#[cfg(feature = "processing")]
pub mod payroll;

#[cfg(feature = "processing")]
pub use archive::{inspect, Inventory, MAX_ARCHIVE_BYTES};

pub mod registry;
#[cfg(feature = "registry-xlsx")]
pub mod registry_xlsx;

pub mod import_model;
#[cfg(feature = "processing")]
pub mod ingestion;
#[cfg(feature = "registry-xlsx")]
pub mod rubric_import;
pub mod rubrics;

#[cfg(feature = "processing")]
pub mod business;
