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
use crate::types::{Kind, RepoInfo, RequestBudget, StoredItem};

#[cfg_attr(test, mockall::automock)]
pub trait Inventory: Send + Sync {
    fn account(&self) -> Result<String, PortError>;
    fn requests_left(&self) -> Result<RequestBudget, PortError>;
    fn repos(&self) -> Result<Vec<RepoInfo>, PortError>;
    fn images(&self) -> Result<Vec<String>, PortError>;
    fn list(&self, kind: Kind, place: &str) -> Result<Vec<StoredItem>, PortError>;
}
