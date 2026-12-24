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

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use thiserror::Error;

use super::{PlaceError, PlaceReader};
use crate::port::{Clock, Inventory, PortError, SnapshotStore};
use crate::types::{Kind, ScanFailure, ScanSnapshot, StoredItem};
use crate::util::error_chain;

#[derive(Debug, Error)]
pub enum ScanError {
    #[error("reading the account of the login")]
    Account(#[source] PortError),
    #[error("listing the repos of {account}")]
    Repos {
        account: String,
        #[source]
        source: PortError,
    },
    #[error("listing the container images of {account}")]
    Images {
        account: String,
        #[source]
        source: PortError,
    },
    #[error("saving the scan")]
    Save(#[source] PortError),
    #[error("reading the GitHub request limit")]
    Budget(#[source] PortError),
    #[error(
        "GitHub allows {remaining} more API requests this hour and the scan needs at least {needed} more. Run ghc again in {minutes} minutes"
    )]
    OutOfRequests {
        remaining: u64,
        needed: u64,
        minutes: i64,
    },
}

pub trait Scanner: Send + Sync {
    fn scan(&self) -> Result<ScanSnapshot, ScanError>;
}

pub struct ScanController {
    inventory: Arc<dyn Inventory>,
    reader: Arc<PlaceReader>,
    store: Arc<dyn SnapshotStore>,
    clock: Arc<dyn Clock>,
    workers: usize,
}

type Listing = Result<Vec<StoredItem>, PlaceError>;

impl ScanController {
    pub fn new(
        inventory: Arc<dyn Inventory>,
        reader: Arc<PlaceReader>,
        store: Arc<dyn SnapshotStore>,
        clock: Arc<dyn Clock>,
        workers: usize,
    ) -> Self {
        Self {
            inventory,
            reader,
            store,
            clock,
            workers: workers.max(1),
        }
    }

    fn refuse_when_out_of_requests(&self, needed: usize) -> Result<(), ScanError> {
        let budget = self.inventory.requests_left().map_err(ScanError::Budget)?;
        let needed = needed as u64;
        if budget.remaining >= needed {
            return Ok(());
        }
        Err(ScanError::OutOfRequests {
            remaining: budget.remaining,
            needed,
            minutes: (budget.resets_at - self.clock.now() + 59).max(60) / 60,
        })
    }

    fn list_all(&self, jobs: &[(Kind, String)]) -> Vec<Listing> {
        let next = AtomicUsize::new(0);
        let done: Mutex<Vec<(usize, Listing)>> = Mutex::new(Vec::with_capacity(jobs.len()));
        thread::scope(|scope| {
            for _ in 0..self.workers.min(jobs.len()) {
                scope.spawn(|| loop {
                    let index = next.fetch_add(1, Ordering::SeqCst);
                    let Some((kind, place)) = jobs.get(index) else {
                        return;
                    };
                    let listing = self.reader.list(*kind, place);
                    done.lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .push((index, listing));
                });
            }
        });
        let mut done = done
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        done.sort_by_key(|(index, _)| *index);
        done.into_iter().map(|(_, listing)| listing).collect()
    }
}

impl Scanner for ScanController {
    fn scan(&self) -> Result<ScanSnapshot, ScanError> {
        let account = self.inventory.account().map_err(ScanError::Account)?;
        let repos = self.inventory.repos().map_err(|source| ScanError::Repos {
            account: account.clone(),
            source,
        })?;
        let images = self
            .inventory
            .images()
            .map_err(|source| ScanError::Images {
                account: account.clone(),
                source,
            })?;
        let jobs: Vec<(Kind, String)> = Kind::ALL
            .into_iter()
            .flat_map(|kind| {
                let places: Vec<String> = if kind.lives_in_a_repo() {
                    repos.iter().map(|repo| repo.name.clone()).collect()
                } else {
                    images.clone()
                };
                places.into_iter().map(move |place| (kind, place))
            })
            .collect();
        self.refuse_when_out_of_requests(jobs.len())?;
        let mut snapshot = ScanSnapshot {
            account,
            taken_at: self.clock.now(),
            repos,
            ..ScanSnapshot::default()
        };
        for ((kind, place), listing) in jobs.iter().zip(self.list_all(&jobs)) {
            match listing {
                Ok(items) => snapshot.items.extend(items),
                Err(error) => snapshot.failures.push(ScanFailure {
                    kind: *kind,
                    place: place.clone(),
                    reason: error_chain(&error),
                }),
            }
        }
        if !snapshot.failures.is_empty() {
            self.refuse_when_out_of_requests(snapshot.failures.len())?;
        }
        snapshot.items.sort_by(|a, b| {
            (a.kind, &a.place, b.created_at, a.id).cmp(&(b.kind, &b.place, a.created_at, b.id))
        });
        self.store.save_scan(&snapshot).map_err(ScanError::Save)?;
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::{MockClock, MockImageRegistry, MockInventory, MockSnapshotStore};
    use crate::types::{RepoInfo, RequestBudget};

    fn item(kind: Kind, place: &str, id: u64, created_at: i64) -> StoredItem {
        StoredItem {
            kind,
            place: place.into(),
            id,
            name: format!("item-{id}"),
            bytes: Some(10),
            created_at,
            tags: vec![],
            parts: vec![],
            blobs: vec![],
            latest: false,
        }
    }

    fn repo(name: &str) -> RepoInfo {
        RepoInfo {
            name: name.into(),
            private: false,
            git_bytes: 0,
        }
    }

    fn clock() -> Arc<MockClock> {
        let mut clock = MockClock::new();
        clock.expect_now().return_const(1_000_i64);
        Arc::new(clock)
    }

    fn controller(mut inventory: MockInventory, workers: usize) -> ScanController {
        inventory.expect_requests_left().returning(|| {
            Ok(RequestBudget {
                remaining: 5_000,
                resets_at: 1_000,
            })
        });
        let inventory = Arc::new(inventory);
        let mut registry = MockImageRegistry::new();
        registry.expect_layouts().returning(|_, _| Ok(vec![]));
        let reader = Arc::new(PlaceReader::new(inventory.clone(), Arc::new(registry)));
        let mut store = MockSnapshotStore::new();
        store
            .expect_save_scan()
            .returning(|_| Ok("/state/scans/scan.json".into()));
        ScanController::new(inventory, reader, Arc::new(store), clock(), workers)
    }

    fn inventory_with_two_repos_and_one_image() -> MockInventory {
        let mut inventory = MockInventory::new();
        inventory.expect_account().returning(|| Ok("octo".into()));
        inventory
            .expect_repos()
            .returning(|| Ok(vec![repo("alpha"), repo("beta")]));
        inventory
            .expect_images()
            .returning(|| Ok(vec!["tool".into()]));
        inventory
    }

    #[test]
    fn a_scan_lists_every_kind_in_every_repo_and_images_by_image_name() {
        let mut inventory = inventory_with_two_repos_and_one_image();
        inventory.expect_list().returning(|kind, place| {
            Ok(vec![item(
                kind,
                place,
                place.len() as u64 + kind as u64 * 10,
                5,
            )])
        });
        let snapshot = controller(inventory, 3).scan().unwrap();
        let seen: Vec<(Kind, &str)> = snapshot
            .items
            .iter()
            .map(|i| (i.kind, i.place.as_str()))
            .collect();
        assert_eq!(
            seen,
            vec![
                (Kind::Release, "alpha"),
                (Kind::Release, "beta"),
                (Kind::Image, "tool"),
                (Kind::ActionsCache, "alpha"),
                (Kind::ActionsCache, "beta"),
                (Kind::ActionsArtifact, "alpha"),
                (Kind::ActionsArtifact, "beta"),
            ]
        );
        assert_eq!(snapshot.account, "octo");
        assert_eq!(snapshot.taken_at, 1_000);
        assert!(snapshot.failures.is_empty());
    }

    fn budget(remaining: u64) -> RequestBudget {
        RequestBudget {
            remaining,
            resets_at: 1_301,
        }
    }

    #[test]
    fn a_scan_that_the_request_limit_cannot_cover_stops_before_it_lists_any_place() {
        let mut inventory = inventory_with_two_repos_and_one_image();
        inventory.expect_requests_left().returning(|| Ok(budget(6)));
        let error = controller(inventory, 3).scan().unwrap_err();
        assert_eq!(
            error.to_string(),
            "GitHub allows 6 more API requests this hour and the scan needs at least 7 more. Run ghc again in 6 minutes"
        );
    }

    #[test]
    fn a_scan_that_used_up_the_request_limit_is_an_error_and_never_a_result() {
        let mut inventory = inventory_with_two_repos_and_one_image();
        inventory
            .expect_requests_left()
            .times(1)
            .returning(|| Ok(budget(5_000)));
        inventory.expect_requests_left().returning(|| Ok(budget(0)));
        inventory
            .expect_list()
            .returning(|_, _| Err("API rate limit exceeded".into()));
        let error = controller(inventory, 3).scan().unwrap_err();
        assert!(
            matches!(
                error,
                ScanError::OutOfRequests {
                    remaining: 0,
                    needed: 7,
                    minutes: 6
                }
            ),
            "{error}"
        );
    }

    #[test]
    fn the_newest_item_of_a_place_comes_first() {
        let mut inventory = inventory_with_two_repos_and_one_image();
        inventory.expect_list().returning(|kind, place| {
            if kind == Kind::Release && place == "alpha" {
                return Ok(vec![item(kind, place, 1, 100), item(kind, place, 2, 300)]);
            }
            Ok(vec![])
        });
        let snapshot = controller(inventory, 1).scan().unwrap();
        let ids: Vec<u64> = snapshot.items.iter().map(|i| i.id).collect();
        assert_eq!(ids, vec![2, 1]);
    }

    #[test]
    fn a_place_that_cannot_be_listed_is_a_named_failure_and_the_rest_still_scans() {
        let mut inventory = inventory_with_two_repos_and_one_image();
        inventory.expect_list().returning(|kind, place| {
            if kind == Kind::ActionsCache && place == "beta" {
                return Err("HTTP 403".into());
            }
            Ok(vec![item(kind, place, 1, 5)])
        });
        let snapshot = controller(inventory, 4).scan().unwrap();
        assert_eq!(snapshot.items.len(), 6);
        assert_eq!(
            snapshot.failures,
            vec![ScanFailure {
                kind: Kind::ActionsCache,
                place: "beta".into(),
                reason: "listing the Actions caches of beta: HTTP 403".into(),
            }]
        );
    }

    #[test]
    fn a_login_that_cannot_be_read_stops_the_scan_by_name() {
        let mut inventory = MockInventory::new();
        inventory
            .expect_account()
            .returning(|| Err("gh is not logged in".into()));
        let error = controller(inventory, 2).scan().unwrap_err();
        assert_eq!(
            error_chain(&error),
            "reading the account of the login: gh is not logged in"
        );
    }
}
