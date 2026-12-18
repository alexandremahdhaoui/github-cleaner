use super::PortError;
use crate::types::Removal;

#[cfg_attr(test, mockall::automock)]
pub trait Remover: Send + Sync {
    fn delete_release(&self, repo: &str, id: u64) -> Result<Removal, PortError>;
    fn delete_image_version(&self, image: &str, id: u64) -> Result<Removal, PortError>;
    fn delete_actions_cache(&self, repo: &str, id: u64) -> Result<Removal, PortError>;
    fn delete_actions_artifact(&self, repo: &str, id: u64) -> Result<Removal, PortError>;
}
