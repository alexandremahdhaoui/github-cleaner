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

mod clock;
mod delete_log;
mod image_registry;
mod inventory;
mod pin_source;
mod remover;
mod snapshot_store;

pub use clock::Clock;
pub use delete_log::DeleteLog;
pub use image_registry::ImageRegistry;
pub use inventory::Inventory;
pub use pin_source::PinSource;
pub use remover::Remover;
pub use snapshot_store::SnapshotStore;

#[cfg(test)]
pub use clock::MockClock;
#[cfg(test)]
pub use delete_log::MockDeleteLog;
#[cfg(test)]
pub use image_registry::MockImageRegistry;
#[cfg(test)]
pub use inventory::MockInventory;
#[cfg(test)]
pub use pin_source::MockPinSource;
#[cfg(test)]
pub use remover::MockRemover;
#[cfg(test)]
pub use snapshot_store::MockSnapshotStore;

pub type PortError = Box<dyn std::error::Error + Send + Sync>;
