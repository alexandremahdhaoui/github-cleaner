use super::PortError;
use crate::types::ImageLayout;

#[cfg_attr(test, mockall::automock)]
pub trait ImageRegistry: Send + Sync {
    fn layouts(&self, image: &str, digests: &[String]) -> Result<Vec<ImageLayout>, PortError>;
}
