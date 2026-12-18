use serde::{Deserialize, Serialize};

use super::{Kind, RepoInfo, StoredItem};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestBudget {
    pub remaining: u64,
    pub resets_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanFailure {
    pub kind: Kind,
    pub place: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanSnapshot {
    pub account: String,
    pub taken_at: i64,
    pub repos: Vec<RepoInfo>,
    pub items: Vec<StoredItem>,
    pub failures: Vec<ScanFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageNode {
    pub name: String,
    pub bytes: u64,
    pub items: usize,
    pub unsized_items: usize,
    pub children: Vec<UsageNode>,
}
