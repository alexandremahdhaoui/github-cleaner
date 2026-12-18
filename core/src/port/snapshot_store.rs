use super::PortError;
use crate::types::{CleanupPlan, ScanSnapshot};

#[cfg_attr(test, mockall::automock)]
pub trait SnapshotStore: Send + Sync {
    fn save_scan(&self, snapshot: &ScanSnapshot) -> Result<String, PortError>;
    fn newest_scan(&self) -> Result<Option<ScanSnapshot>, PortError>;
    fn save_plan(&self, plan: &CleanupPlan) -> Result<String, PortError>;
    fn load_plan(&self, path: &str) -> Result<CleanupPlan, PortError>;
}
