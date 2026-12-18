use super::PortError;
use crate::types::DeleteRecord;

#[cfg_attr(test, mockall::automock)]
pub trait DeleteLog: Send + Sync {
    fn record(&self, record: &DeleteRecord) -> Result<(), PortError>;
}
