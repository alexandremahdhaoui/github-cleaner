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

use std::collections::BTreeMap;
use std::sync::Arc;

use thiserror::Error;

use super::GuardController;
use crate::port::{Clock, PinSource, PortError, SnapshotStore};
use crate::types::{CleanupPlan, Kind, ScanSnapshot, StoredItem};

const RECENT_SCAN_SECONDS: i64 = 3_600;

#[derive(Debug, Error)]
pub enum PlanError {
    #[error("reading the pin files")]
    Pins(#[source] PortError),
    #[error("looking for a saved scan")]
    SavedScan(#[source] PortError),
    #[error("saving the plan")]
    Save(#[source] PortError),
    #[error("loading the plan {path}")]
    Load {
        path: String,
        #[source]
        source: PortError,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedPlan {
    pub plan: CleanupPlan,
    pub path: String,
}

pub trait Planner: Send + Sync {
    fn recent_scan(&self) -> Result<Option<ScanSnapshot>, PlanError>;
    fn plan(&self, snapshot: &ScanSnapshot) -> Result<SavedPlan, PlanError>;
    fn load_plan(&self, path: &str) -> Result<SavedPlan, PlanError>;
}

pub struct PlanController {
    guard: Arc<GuardController>,
    pins: Arc<dyn PinSource>,
    store: Arc<dyn SnapshotStore>,
    clock: Arc<dyn Clock>,
}

impl PlanController {
    pub fn new(
        guard: Arc<GuardController>,
        pins: Arc<dyn PinSource>,
        store: Arc<dyn SnapshotStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            guard,
            pins,
            store,
            clock,
        }
    }
}

impl Planner for PlanController {
    fn recent_scan(&self) -> Result<Option<ScanSnapshot>, PlanError> {
        let newest = self.store.newest_scan().map_err(PlanError::SavedScan)?;
        let now = self.clock.now();
        Ok(newest
            .filter(|scan| scan.failures.is_empty())
            .filter(|scan| (0..RECENT_SCAN_SECONDS).contains(&(now - scan.taken_at))))
    }

    fn load_plan(&self, path: &str) -> Result<SavedPlan, PlanError> {
        let plan = self
            .store
            .load_plan(path)
            .map_err(|source| PlanError::Load {
                path: path.to_string(),
                source,
            })?;
        Ok(SavedPlan {
            plan,
            path: path.to_string(),
        })
    }

    fn plan(&self, snapshot: &ScanSnapshot) -> Result<SavedPlan, PlanError> {
        let pins = self.pins.pin_texts().map_err(PlanError::Pins)?;
        let now = self.clock.now();
        let mut listings: BTreeMap<(Kind, &str), Vec<StoredItem>> = BTreeMap::new();
        for item in &snapshot.items {
            listings
                .entry((item.kind, item.place.as_str()))
                .or_default()
                .push(item.clone());
        }
        let entries = listings
            .values()
            .flat_map(|listing| self.guard.judge(&pins, now, listing))
            .collect();
        let plan = CleanupPlan {
            account: snapshot.account.clone(),
            scan_taken_at: snapshot.taken_at,
            made_at: now,
            entries,
        };
        let path = self.store.save_plan(&plan).map_err(PlanError::Save)?;
        Ok(SavedPlan { plan, path })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, Ordering};

    use crate::port::{MockClock, MockPinSource, MockSnapshotStore};
    use crate::types::{CleanRule, PinText, Policy, ScanFailure};
    use crate::util::error_chain;

    const DAY: i64 = 86_400;

    fn release(place: &str, id: u64, age_days: i64, tag: &str) -> StoredItem {
        StoredItem {
            kind: Kind::Release,
            place: place.into(),
            id,
            name: tag.into(),
            bytes: Some(100),
            created_at: (1_000 - age_days) * DAY,
            tags: vec![tag.into()],
            parts: vec![],
            blobs: vec![],
            latest: false,
        }
    }

    fn controller(pins: MockPinSource) -> PlanController {
        let policy = Policy::new(vec![CleanRule {
            kind: Kind::Release,
            place: "tool".into(),
            max_age_days: 30,
            keep_newest: 1,
        }])
        .unwrap();
        let mut clock = MockClock::new();
        clock.expect_now().return_const(1_000 * DAY);
        let mut store = MockSnapshotStore::new();
        store
            .expect_save_plan()
            .returning(|_| Ok("/state/plans/plan.json".into()));
        store.expect_newest_scan().returning(|| {
            Ok(Some(ScanSnapshot {
                taken_at: 1_000 * DAY - SCAN_AGE.load(Ordering::SeqCst),
                ..ScanSnapshot::default()
            }))
        });
        store
            .expect_load_plan()
            .returning(|_| Err("No such file".into()));
        PlanController::new(
            Arc::new(GuardController::new(policy)),
            Arc::new(pins),
            Arc::new(store),
            Arc::new(clock),
        )
    }

    static SCAN_AGE: AtomicI64 = AtomicI64::new(0);

    #[test]
    fn a_saved_scan_with_a_failed_read_is_never_offered() {
        let mut store = MockSnapshotStore::new();
        store.expect_newest_scan().returning(|| {
            Ok(Some(ScanSnapshot {
                taken_at: 1_000 * DAY,
                failures: vec![ScanFailure {
                    kind: Kind::Release,
                    place: "tool".into(),
                    reason: "API rate limit exceeded".into(),
                }],
                ..ScanSnapshot::default()
            }))
        });
        let mut clock = MockClock::new();
        clock.expect_now().return_const(1_000 * DAY);
        let controller = PlanController::new(
            Arc::new(GuardController::new(Policy::new(vec![]).unwrap())),
            Arc::new(MockPinSource::new()),
            Arc::new(store),
            Arc::new(clock),
        );
        assert_eq!(controller.recent_scan().unwrap(), None);
    }

    #[test]
    fn a_saved_scan_is_offered_only_while_it_is_under_one_hour_old() {
        let controller = controller(MockPinSource::new());
        for (age, offered) in [(0, true), (3_599, true), (3_600, false), (-5, false)] {
            SCAN_AGE.store(age, Ordering::SeqCst);
            assert_eq!(
                controller.recent_scan().unwrap().is_some(),
                offered,
                "age {age}"
            );
        }
    }

    #[test]
    fn a_plan_file_that_cannot_be_loaded_is_refused_by_name() {
        let error = controller(MockPinSource::new())
            .load_plan("/tmp/plan.json")
            .unwrap_err();
        assert_eq!(
            error_chain(&error),
            "loading the plan /tmp/plan.json: No such file"
        );
    }

    #[test]
    fn a_plan_judges_each_place_alone_and_keeps_every_item_visible() {
        let mut pins = MockPinSource::new();
        pins.expect_pin_texts().returning(|| {
            Ok(vec![PinText {
                source: "/pins".into(),
                text: "v2".into(),
            }])
        });
        let snapshot = ScanSnapshot {
            account: "octo".into(),
            taken_at: 77,
            items: vec![
                release("other", 9, 900, "v1"),
                release("tool", 4, 5, "v4"),
                release("tool", 3, 200, "v3"),
                release("tool", 2, 300, "v2"),
            ],
            ..ScanSnapshot::default()
        };
        let saved = controller(pins).plan(&snapshot).unwrap();
        assert_eq!(saved.path, "/state/plans/plan.json");
        let plan = saved.plan;
        let verdicts: Vec<(&str, &str, Option<&str>)> = plan
            .entries
            .iter()
            .map(|entry| {
                (
                    entry.item.place.as_str(),
                    entry.item.name.as_str(),
                    entry.refusal.as_ref().map(|refusal| refusal.rule.name()),
                )
            })
            .collect();
        assert_eq!(
            verdicts,
            vec![
                ("other", "v1", Some("no-rule")),
                ("tool", "v4", Some("newest-kept")),
                ("tool", "v3", None),
                ("tool", "v2", Some("pinned")),
            ]
        );
        assert_eq!(
            (plan.account.as_str(), plan.scan_taken_at, plan.made_at),
            ("octo", 77, 1_000 * DAY)
        );
        assert_eq!(plan.freed_bytes(), 100);
    }

    #[test]
    fn a_pin_file_that_cannot_be_read_stops_the_plan_by_name() {
        let mut pins = MockPinSource::new();
        pins.expect_pin_texts()
            .returning(|| Err("reading /pins/gone.yaml: No such file".into()));
        let error = controller(pins).plan(&ScanSnapshot::default()).unwrap_err();
        assert_eq!(
            error_chain(&error),
            "reading the pin files: reading /pins/gone.yaml: No such file"
        );
    }
}
