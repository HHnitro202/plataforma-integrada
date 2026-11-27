use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlatformStatus {
    pub companies: i64,
    pub queued: i64,
    pub completed: i64,
}

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod identifier;
pub mod registry;
