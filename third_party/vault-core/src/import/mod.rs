pub mod bitwarden;
pub mod keepass;

use crate::models::NewEntry;

/// Common import result.
#[derive(Debug, Default)]
pub struct ImportReport {
    pub entries: Vec<NewEntry>,
    pub skipped: usize,
    pub notes: Vec<String>,
}
