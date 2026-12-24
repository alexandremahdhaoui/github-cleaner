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

pub mod delete_log_adapter;
pub mod gh_token_adapter;
pub mod github_routes;
pub mod github_wire;
pub mod octocrab_adapter;
pub mod pin_file_adapter;
pub mod policy_file_adapter;
pub mod registry_adapter;
pub mod snapshot_file_adapter;
pub mod system_clock;

#[cfg(test)]
mod test_dir;
