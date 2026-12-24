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

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use thiserror::Error;

use super::{GuardController, PlaceReader};
use crate::port::{Clock, DeleteLog, Inventory, PinSource, PortError, Remover};
use crate::types::{
    CleanOutcome, CleanupPlan, DeleteRecord, ItemKey, Kind, PinText, PlanEntry, Refusal, Removal,
    Rule, StoredItem,
};
use crate::util::error_chain;

#[derive(Debug, Error)]
pub enum CleanError {
    #[error("reading the pin files")]
    Pins(#[source] PortError),
    #[error("writing the delete log for {item}. The run stops so no delete goes unrecorded")]
    Log {
        item: String,
        #[source]
        source: PortError,
    },
}

pub type CleanResult = (StoredItem, CleanOutcome);

pub trait Cleaner: Send + Sync {
    fn clean(
        &self,
        plan: &CleanupPlan,
        selected: &HashSet<ItemKey>,
        on_outcome: &mut dyn FnMut(&StoredItem, &CleanOutcome),
    ) -> Result<Vec<CleanResult>, CleanError>;
}

pub struct CleanController {
    inventory: Arc<dyn Inventory>,
    reader: Arc<PlaceReader>,
    guard: Arc<GuardController>,
    pins: Arc<dyn PinSource>,
    remover: Arc<dyn Remover>,
    log: Arc<dyn DeleteLog>,
    clock: Arc<dyn Clock>,
}

struct Run<'a> {
    plan: &'a CleanupPlan,
    selected: &'a HashSet<ItemKey>,
    pins: Vec<PinText>,
    on_outcome: &'a mut dyn FnMut(&StoredItem, &CleanOutcome),
    results: Vec<CleanResult>,
}

impl Run<'_> {
    fn report(&mut self, item: &StoredItem, outcome: CleanOutcome) {
        (self.on_outcome)(item, &outcome);
        self.results.push((item.clone(), outcome));
    }

    fn refuse_all(&mut self, entries: &[&PlanEntry], rule: Rule, detail: &str) {
        for entry in entries {
            let refusal = Refusal {
                rule,
                detail: detail.to_string(),
            };
            self.report(&entry.item, CleanOutcome::Refused(refusal));
        }
    }
}

fn is_part(item: &StoredItem) -> bool {
    item.is_image_part()
}

fn changed_fields(planned: &StoredItem, current: &StoredItem) -> String {
    let fields = [
        ("name", planned.name != current.name),
        ("size", planned.bytes != current.bytes),
        ("creation time", planned.created_at != current.created_at),
        ("tags", planned.tags != current.tags),
        ("parts", planned.parts != current.parts),
        ("layers", planned.blobs != current.blobs),
        ("latest mark", planned.latest != current.latest),
    ];
    let changed: Vec<&str> = fields
        .into_iter()
        .filter(|(_, differs)| *differs)
        .map(|(field, _)| field)
        .collect();
    format!("GitHub now reports another {}", changed.join(" and "))
}

impl CleanController {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        inventory: Arc<dyn Inventory>,
        reader: Arc<PlaceReader>,
        guard: Arc<GuardController>,
        pins: Arc<dyn PinSource>,
        remover: Arc<dyn Remover>,
        log: Arc<dyn DeleteLog>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            inventory,
            reader,
            guard,
            pins,
            remover,
            log,
            clock,
        }
    }

    fn remove(&self, item: &StoredItem) -> Result<Removal, PortError> {
        match item.kind {
            Kind::Release => self.remover.delete_release(&item.place, item.id),
            Kind::Image => self.remover.delete_image_version(&item.place, item.id),
            Kind::ActionsCache => self.remover.delete_actions_cache(&item.place, item.id),
            Kind::ActionsArtifact => self.remover.delete_actions_artifact(&item.place, item.id),
        }
    }

    fn record(
        &self,
        plan: &CleanupPlan,
        item: &StoredItem,
        outcome: Removal,
    ) -> Result<(), CleanError> {
        let record = DeleteRecord {
            time: self.clock.now(),
            account: plan.account.clone(),
            outcome,
            item: item.clone(),
        };
        self.log.record(&record).map_err(|source| CleanError::Log {
            item: item.title(),
            source,
        })
    }

    fn refusals_from_the_plan(&self, run: &Run, listing: &[StoredItem]) -> HashMap<u64, Refusal> {
        let Some(first) = listing.first() else {
            return HashMap::new();
        };
        let planned: HashMap<u64, &PlanEntry> = run
            .plan
            .entries
            .iter()
            .filter(|entry| entry.item.kind == first.kind && entry.item.place == first.place)
            .map(|entry| (entry.item.id, entry))
            .collect();
        let changed = |detail: String| Refusal {
            rule: Rule::ChangedSincePlan,
            detail,
        };
        listing
            .iter()
            .filter_map(|item| {
                let refusal = match planned.get(&item.id) {
                    None => changed("the plan does not hold it".to_string()),
                    Some(entry) if entry.refusal.is_some() => entry.refusal.clone()?,
                    Some(entry) if entry.item != *item => {
                        changed(changed_fields(&entry.item, item))
                    }
                    Some(_) if !is_part(item) && !run.selected.contains(&item.key()) => Refusal {
                        rule: Rule::NotSelected,
                        detail: "it was left out of the selection".to_string(),
                    },
                    Some(_) => return None,
                };
                Some((item.id, refusal))
            })
            .collect()
    }

    fn clean_place(&self, run: &mut Run, wanted: &[&PlanEntry]) -> Result<(), CleanError> {
        let first = &wanted[0].item;
        let listing = match self.reader.list(first.kind, &first.place) {
            Ok(listing) => listing,
            Err(error) => {
                run.refuse_all(wanted, Rule::FactsUnavailable, &error_chain(&error));
                return Ok(());
            }
        };
        let already_refused = self.refusals_from_the_plan(run, &listing);
        let verdicts: HashMap<u64, Option<Refusal>> = self
            .guard
            .judge_with(&run.pins, self.clock.now(), &listing, &already_refused)
            .into_iter()
            .map(|entry| (entry.item.id, entry.refusal))
            .collect();
        let mut parts_first: Vec<&PlanEntry> = wanted.to_vec();
        parts_first.sort_by_key(|entry| !is_part(&entry.item));
        let mut parts_still_there: HashSet<&str> = HashSet::new();
        for entry in parts_first {
            let item = &entry.item;
            let outcome = match verdicts.get(&item.id) {
                None => {
                    self.record(run.plan, item, Removal::Gone)?;
                    CleanOutcome::Removed(Removal::Gone)
                }
                Some(Some(refusal)) => CleanOutcome::Refused(refusal.clone()),
                Some(None) => match item
                    .parts
                    .iter()
                    .find(|part| parts_still_there.contains(part.as_str()))
                {
                    Some(part) => CleanOutcome::Failed(format!("its part {part} was not deleted")),
                    None => match self.remove(item) {
                        Ok(removal) => {
                            self.record(run.plan, item, removal)?;
                            CleanOutcome::Removed(removal)
                        }
                        Err(error) => CleanOutcome::Failed(error_chain(&*error)),
                    },
                },
            };
            if is_part(item) && matches!(outcome, CleanOutcome::Failed(_)) {
                parts_still_there.insert(item.name.as_str());
            }
            run.report(item, outcome);
        }
        Ok(())
    }
}

impl Cleaner for CleanController {
    fn clean(
        &self,
        plan: &CleanupPlan,
        selected: &HashSet<ItemKey>,
        on_outcome: &mut dyn FnMut(&StoredItem, &CleanOutcome),
    ) -> Result<Vec<CleanResult>, CleanError> {
        let going: HashSet<ItemKey> = plan
            .going(selected)
            .into_iter()
            .map(StoredItem::key)
            .collect();
        let wanted: Vec<&PlanEntry> = plan
            .entries
            .iter()
            .filter(|entry| entry.refusal.is_none() && going.contains(&entry.item.key()))
            .collect();
        let mut run = Run {
            plan,
            selected,
            pins: vec![],
            on_outcome,
            results: Vec::with_capacity(wanted.len()),
        };
        match self.inventory.account() {
            Err(error) => {
                let detail = format!("reading the account of the login: {}", error_chain(&*error));
                run.refuse_all(&wanted, Rule::FactsUnavailable, &detail);
                return Ok(run.results);
            }
            Ok(account) if account != plan.account => {
                let detail = format!(
                    "the plan belongs to {} and the login is {account}",
                    plan.account
                );
                run.refuse_all(&wanted, Rule::WrongAccount, &detail);
                return Ok(run.results);
            }
            Ok(_) => {}
        }
        run.pins = self.pins.pin_texts().map_err(CleanError::Pins)?;
        let mut places: BTreeMap<(Kind, &str), Vec<&PlanEntry>> = BTreeMap::new();
        for entry in wanted {
            places
                .entry((entry.item.kind, entry.item.place.as_str()))
                .or_default()
                .push(entry);
        }
        for wanted_here in places.values() {
            self.clean_place(&mut run, wanted_here)?;
        }
        Ok(run.results)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::port::{
        MockClock, MockDeleteLog, MockImageRegistry, MockInventory, MockPinSource, MockRemover,
    };
    use crate::types::{CleanRule, ImageLayout, ImagePart, Policy};

    const DAY: i64 = 86_400;
    const NOW: i64 = 1_000 * DAY;

    fn item(kind: Kind, id: u64, age_days: i64, tags: &[&str], parts: &[&str]) -> StoredItem {
        StoredItem {
            kind,
            place: "tool".into(),
            id,
            name: match kind {
                Kind::Image => format!("sha256:{id:02}"),
                _ => format!("item-{id}"),
            },
            bytes: match kind {
                Kind::Image => Some(0),
                _ => Some(10),
            },
            created_at: NOW - age_days * DAY,
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            parts: parts.iter().map(|part| part.to_string()).collect(),
            blobs: vec![],
            latest: false,
        }
    }

    fn release(id: u64, age_days: i64, tag: &str) -> StoredItem {
        item(Kind::Release, id, age_days, &[tag], &[])
    }

    struct World {
        account: &'static str,
        listing: Result<Vec<StoredItem>, &'static str>,
        pin_text: &'static str,
        failing_deletes: Vec<u64>,
        log_fails: bool,
    }

    impl Default for World {
        fn default() -> Self {
            Self {
                account: "octo",
                listing: Ok(vec![]),
                pin_text: "",
                failing_deletes: vec![],
                log_fails: false,
            }
        }
    }

    struct Seen {
        deleted: Arc<Mutex<Vec<(Kind, u64)>>>,
        logged: Arc<Mutex<Vec<(u64, Removal)>>>,
        results: Result<Vec<CleanResult>, CleanError>,
    }

    impl Seen {
        fn deleted(&self) -> Vec<(Kind, u64)> {
            self.deleted.lock().unwrap().clone()
        }

        fn logged(&self) -> Vec<(u64, Removal)> {
            self.logged.lock().unwrap().clone()
        }

        fn outcomes(&self) -> Vec<(u64, String)> {
            self.results
                .as_ref()
                .unwrap()
                .iter()
                .map(|(item, outcome)| {
                    let text = match outcome {
                        CleanOutcome::Removed(Removal::Deleted) => "deleted".to_string(),
                        CleanOutcome::Removed(Removal::Gone) => "gone".to_string(),
                        CleanOutcome::Refused(refusal) => refusal.rule.name().to_string(),
                        CleanOutcome::Failed(reason) => format!("failed: {reason}"),
                    };
                    (item.id, text)
                })
                .collect()
        }
    }

    fn policy() -> Policy {
        let rule = |kind| CleanRule {
            kind,
            place: "tool".into(),
            max_age_days: 30,
            keep_newest: 1,
        };
        Policy::new(vec![rule(Kind::Release), rule(Kind::Image)]).unwrap()
    }

    fn plan_of(listing: &[StoredItem]) -> CleanupPlan {
        CleanupPlan {
            account: "octo".into(),
            scan_taken_at: NOW,
            made_at: NOW,
            entries: GuardController::new(policy()).judge(&[], NOW, listing),
        }
    }

    fn select(ids: &[u64], kind: Kind) -> HashSet<ItemKey> {
        ids.iter()
            .map(|id| ItemKey {
                kind,
                place: "tool".into(),
                id: *id,
            })
            .collect()
    }

    fn run(world: World, plan: &CleanupPlan, selected: &HashSet<ItemKey>) -> Seen {
        let mut inventory = MockInventory::new();
        let account = world.account;
        inventory
            .expect_account()
            .returning(move || Ok(account.to_string()));
        let listing = world.listing;
        inventory
            .expect_list()
            .returning(move |_, _| listing.clone().map_err(Into::into));
        let inventory = Arc::new(inventory);

        let mut registry = MockImageRegistry::new();
        let layouts: Vec<ImageLayout> = match &inventory.list(Kind::Image, "tool") {
            Ok(versions) => versions
                .iter()
                .filter(|version| !version.tags.is_empty())
                .map(|version| ImageLayout {
                    digest: version.name.clone(),
                    blobs: vec![],
                    parts: version
                        .parts
                        .iter()
                        .map(|part| ImagePart {
                            digest: part.clone(),
                            blobs: vec![],
                        })
                        .collect(),
                })
                .collect(),
            Err(_) => vec![],
        };
        registry
            .expect_layouts()
            .returning(move |_, _| Ok(layouts.clone()));

        let mut pins = MockPinSource::new();
        let pin_text = world.pin_text;
        pins.expect_pin_texts().returning(move || {
            Ok(vec![PinText {
                source: "/pins".into(),
                text: pin_text.to_string(),
            }])
        });

        let deleted = Arc::new(Mutex::new(Vec::new()));
        let mut remover = MockRemover::new();
        let delete = |kind: Kind| {
            let deleted = deleted.clone();
            let failing = world.failing_deletes.clone();
            move |_: &str, id: u64| {
                if failing.contains(&id) {
                    return Err("HTTP 500".into());
                }
                deleted.lock().unwrap().push((kind, id));
                Ok(Removal::Deleted)
            }
        };
        remover
            .expect_delete_release()
            .returning(delete(Kind::Release));
        remover
            .expect_delete_image_version()
            .returning(delete(Kind::Image));
        remover
            .expect_delete_actions_cache()
            .returning(delete(Kind::ActionsCache));
        remover
            .expect_delete_actions_artifact()
            .returning(delete(Kind::ActionsArtifact));

        let logged = Arc::new(Mutex::new(Vec::new()));
        let mut log = MockDeleteLog::new();
        let log_fails = world.log_fails;
        let log_lines = logged.clone();
        log.expect_record().returning(move |record| {
            if log_fails {
                return Err("disk full".into());
            }
            log_lines
                .lock()
                .unwrap()
                .push((record.item.id, record.outcome));
            Ok(())
        });

        let mut clock = MockClock::new();
        clock.expect_now().return_const(NOW);

        let controller = CleanController::new(
            inventory.clone(),
            Arc::new(PlaceReader::new(inventory, Arc::new(registry))),
            Arc::new(GuardController::new(policy())),
            Arc::new(pins),
            Arc::new(remover),
            Arc::new(log),
            Arc::new(clock),
        );
        let results = controller.clean(plan, selected, &mut |_, _| {});
        Seen {
            deleted,
            logged,
            results,
        }
    }

    fn three_releases() -> Vec<StoredItem> {
        vec![
            release(3, 5, "v3"),
            release(2, 200, "v2"),
            release(1, 300, "v1"),
        ]
    }

    #[test]
    fn only_a_selected_entry_of_the_plan_is_deleted_and_each_delete_is_logged() {
        let listing = three_releases();
        let plan = plan_of(&listing);
        let seen = run(
            World {
                listing: Ok(listing),
                ..World::default()
            },
            &plan,
            &select(&[1, 3], Kind::Release),
        );
        assert_eq!(seen.deleted(), vec![(Kind::Release, 1)]);
        assert_eq!(seen.logged(), vec![(1, Removal::Deleted)]);
        assert_eq!(seen.outcomes(), vec![(1, "deleted".to_string())]);
    }

    #[test]
    fn a_plan_of_another_account_deletes_nothing() {
        let listing = three_releases();
        let plan = plan_of(&listing);
        let seen = run(
            World {
                account: "someone-else",
                listing: Ok(listing),
                ..World::default()
            },
            &plan,
            &select(&[1, 2], Kind::Release),
        );
        assert!(seen.deleted().is_empty());
        assert_eq!(
            seen.outcomes(),
            vec![
                (2, "wrong-account".to_string()),
                (1, "wrong-account".to_string())
            ]
        );
    }

    #[test]
    fn a_place_that_cannot_be_listed_again_deletes_nothing() {
        let plan = plan_of(&three_releases());
        let seen = run(
            World {
                listing: Err("HTTP 502"),
                ..World::default()
            },
            &plan,
            &select(&[1, 2], Kind::Release),
        );
        assert!(seen.deleted().is_empty());
        assert_eq!(
            seen.outcomes(),
            vec![
                (2, "facts-unavailable".to_string()),
                (1, "facts-unavailable".to_string())
            ]
        );
    }

    #[test]
    fn an_item_that_changed_since_the_plan_is_refused_and_one_that_is_gone_is_logged_as_gone() {
        let plan = plan_of(&three_releases());
        let mut retagged = release(1, 300, "v1");
        retagged.bytes = Some(99);
        let seen = run(
            World {
                listing: Ok(vec![release(3, 5, "v3"), retagged]),
                ..World::default()
            },
            &plan,
            &select(&[1, 2], Kind::Release),
        );
        assert!(seen.deleted().is_empty());
        assert_eq!(seen.logged(), vec![(2, Removal::Gone)]);
        assert_eq!(
            seen.outcomes(),
            vec![
                (2, "gone".to_string()),
                (1, "changed-since-plan".to_string())
            ]
        );
        let (_, outcome) = &seen.results.as_ref().unwrap()[1];
        assert_eq!(
            outcome,
            &CleanOutcome::Refused(Refusal {
                rule: Rule::ChangedSincePlan,
                detail: "GitHub now reports another size".into()
            })
        );
    }

    #[test]
    fn the_guard_runs_again_so_a_new_pin_or_a_lost_newer_item_keeps_the_entry() {
        let plan = plan_of(&three_releases());
        let pinned_now = run(
            World {
                listing: Ok(three_releases()),
                pin_text: "we now pin v1 here",
                ..World::default()
            },
            &plan,
            &select(&[1, 2], Kind::Release),
        );
        assert_eq!(pinned_now.deleted(), vec![(Kind::Release, 2)]);
        assert_eq!(
            pinned_now.outcomes(),
            vec![(2, "deleted".to_string()), (1, "pinned".to_string())]
        );

        let newest_is_gone = run(
            World {
                listing: Ok(vec![release(2, 200, "v2"), release(1, 300, "v1")]),
                ..World::default()
            },
            &plan,
            &select(&[1, 2], Kind::Release),
        );
        assert_eq!(newest_is_gone.deleted(), vec![(Kind::Release, 1)]);
        assert_eq!(
            newest_is_gone.outcomes(),
            vec![(2, "newest-kept".to_string()), (1, "deleted".to_string())]
        );
    }

    fn three_images() -> Vec<StoredItem> {
        vec![
            item(Kind::Image, 30, 5, &["v3"], &["sha256:31", "sha256:50"]),
            item(Kind::Image, 31, 5, &[], &[]),
            item(Kind::Image, 20, 200, &["v2"], &["sha256:21", "sha256:50"]),
            item(Kind::Image, 21, 200, &[], &[]),
            item(Kind::Image, 10, 300, &["v1"], &["sha256:11", "sha256:12"]),
            item(Kind::Image, 11, 300, &[], &[]),
            item(Kind::Image, 12, 300, &[], &[]),
            item(Kind::Image, 50, 300, &[], &[]),
        ]
    }

    #[test]
    fn the_parts_of_an_image_go_before_the_image_and_a_shared_part_stays() {
        let listing = three_images();
        let plan = plan_of(&listing);
        let seen = run(
            World {
                listing: Ok(listing),
                ..World::default()
            },
            &plan,
            &select(&[10, 20], Kind::Image),
        );
        assert_eq!(
            seen.deleted(),
            vec![
                (Kind::Image, 21),
                (Kind::Image, 11),
                (Kind::Image, 12),
                (Kind::Image, 20),
                (Kind::Image, 10)
            ]
        );
    }

    #[test]
    fn an_image_left_out_of_the_selection_keeps_every_part_it_points_at() {
        let listing = three_images();
        let plan = plan_of(&listing);
        let seen = run(
            World {
                listing: Ok(listing),
                ..World::default()
            },
            &plan,
            &select(&[20], Kind::Image),
        );
        assert_eq!(seen.deleted(), vec![(Kind::Image, 21), (Kind::Image, 20)]);
        assert_eq!(
            seen.outcomes(),
            vec![(21, "deleted".to_string()), (20, "deleted".to_string())]
        );
    }

    #[test]
    fn a_selection_in_one_place_never_lists_or_reports_another_place() {
        let releases = three_releases();
        let mut plan = plan_of(&releases);
        plan.entries.extend(plan_of(&three_images()).entries);
        let seen = run(
            World {
                listing: Ok(releases),
                ..World::default()
            },
            &plan,
            &select(&[1], Kind::Release),
        );
        assert_eq!(seen.deleted(), vec![(Kind::Release, 1)]);
        assert_eq!(seen.logged(), vec![(1, Removal::Deleted)]);
        assert_eq!(seen.outcomes(), vec![(1, "deleted".to_string())]);
    }

    #[test]
    fn an_image_stays_when_one_of_its_parts_could_not_be_deleted() {
        let listing = three_images();
        let plan = plan_of(&listing);
        let seen = run(
            World {
                listing: Ok(listing),
                failing_deletes: vec![12],
                ..World::default()
            },
            &plan,
            &select(&[10], Kind::Image),
        );
        assert_eq!(seen.deleted(), vec![(Kind::Image, 11)]);
        assert_eq!(
            seen.outcomes(),
            vec![
                (11, "deleted".to_string()),
                (12, "failed: HTTP 500".to_string()),
                (10, "failed: its part sha256:12 was not deleted".to_string()),
            ]
        );
    }

    #[test]
    fn a_delete_log_that_cannot_be_written_stops_the_run_after_one_delete() {
        let listing = three_releases();
        let plan = plan_of(&listing);
        let seen = run(
            World {
                listing: Ok(listing),
                log_fails: true,
                ..World::default()
            },
            &plan,
            &select(&[1, 2], Kind::Release),
        );
        assert_eq!(seen.deleted(), vec![(Kind::Release, 2)]);
        assert_eq!(
            error_chain(&seen.results.unwrap_err()),
            "writing the delete log for v2. The run stops so no delete goes unrecorded: disk full"
        );
    }

    #[test]
    fn an_entry_the_plan_refused_is_never_deleted_even_when_selected() {
        let listing = three_releases();
        let plan = plan_of(&listing);
        let seen = run(
            World {
                listing: Ok(listing),
                ..World::default()
            },
            &plan,
            &select(&[3], Kind::Release),
        );
        assert!(seen.deleted().is_empty());
        assert!(seen.outcomes().is_empty());
    }
}
