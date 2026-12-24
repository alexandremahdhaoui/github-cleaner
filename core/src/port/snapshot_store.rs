// Copyright 2026 Alexandre Mahdhaoui
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use super::PortError;
use crate::types::{CleanupPlan, ScanSnapshot};

#[cfg_attr(test, mockall::automock)]
pub trait SnapshotStore: Send + Sync {
    fn save_scan(&self, snapshot: &ScanSnapshot) -> Result<String, PortError>;
    fn newest_scan(&self) -> Result<Option<ScanSnapshot>, PortError>;
    fn save_plan(&self, plan: &CleanupPlan) -> Result<String, PortError>;
    fn load_plan(&self, path: &str) -> Result<CleanupPlan, PortError>;
}
