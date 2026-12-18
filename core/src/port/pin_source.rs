use super::PortError;
use crate::types::PinText;

#[cfg_attr(test, mockall::automock)]
pub trait PinSource: Send + Sync {
    fn pin_texts(&self) -> Result<Vec<PinText>, PortError>;
}
