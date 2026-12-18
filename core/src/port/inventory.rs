use super::PortError;
use crate::types::{Kind, RepoInfo, RequestBudget, StoredItem};

#[cfg_attr(test, mockall::automock)]
pub trait Inventory: Send + Sync {
    fn account(&self) -> Result<String, PortError>;
    fn requests_left(&self) -> Result<RequestBudget, PortError>;
    fn repos(&self) -> Result<Vec<RepoInfo>, PortError>;
    fn images(&self) -> Result<Vec<String>, PortError>;
    fn list(&self, kind: Kind, place: &str) -> Result<Vec<StoredItem>, PortError>;
}
