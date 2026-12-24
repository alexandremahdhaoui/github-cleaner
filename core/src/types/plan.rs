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

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{ItemKey, Kind, StoredItem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rule {
    NoRule,
    TooYoung,
    NewestKept,
    Pinned,
    Latest,
    PartOfKeptImage,
    PartWithoutParent,
    ChangedSincePlan,
    NotSelected,
    WrongAccount,
    FactsUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Removal {
    Deleted,
    Gone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanOutcome {
    Removed(Removal),
    Refused(Refusal),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeleteRecord {
    pub time: i64,
    pub account: String,
    pub outcome: Removal,
    pub item: StoredItem,
}

impl Rule {
    pub fn name(self) -> &'static str {
        match self {
            Rule::NoRule => "no-rule",
            Rule::TooYoung => "too-young",
            Rule::NewestKept => "newest-kept",
            Rule::Pinned => "pinned",
            Rule::Latest => "latest",
            Rule::PartOfKeptImage => "part-of-kept-image",
            Rule::PartWithoutParent => "part-without-parent",
            Rule::ChangedSincePlan => "changed-since-plan",
            Rule::NotSelected => "not-selected",
            Rule::WrongAccount => "wrong-account",
            Rule::FactsUnavailable => "facts-unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refusal {
    pub rule: Rule,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanEntry {
    pub item: StoredItem,
    pub refusal: Option<Refusal>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinText {
    pub source: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CleanupPlan {
    pub account: String,
    pub scan_taken_at: i64,
    pub made_at: i64,
    pub entries: Vec<PlanEntry>,
}

impl CleanupPlan {
    pub fn to_delete(&self) -> impl Iterator<Item = &StoredItem> {
        self.entries
            .iter()
            .filter(|entry| entry.refusal.is_none())
            .map(|entry| &entry.item)
    }

    pub fn selectable(&self) -> impl Iterator<Item = &StoredItem> {
        self.to_delete().filter(|item| !item.is_image_part())
    }

    pub fn going(&self, selected: &HashSet<ItemKey>) -> Vec<&StoredItem> {
        let chosen: Vec<&StoredItem> = self
            .selectable()
            .filter(|item| selected.contains(&item.key()))
            .collect();
        let chosen_ids: HashSet<(&str, u64)> = chosen
            .iter()
            .map(|item| (item.place.as_str(), item.id))
            .collect();
        let follows_only_chosen_images = |part: &&StoredItem| {
            self.entries
                .iter()
                .map(|entry| &entry.item)
                .filter(|image| image.kind == Kind::Image && image.place == part.place)
                .filter(|image| image.parts.contains(&part.name))
                .all(|image| chosen_ids.contains(&(image.place.as_str(), image.id)))
        };
        let parts: Vec<&StoredItem> = self
            .to_delete()
            .filter(|item| item.is_image_part())
            .filter(follows_only_chosen_images)
            .collect();
        chosen.into_iter().chain(parts).collect()
    }

    pub fn freed_bytes(&self) -> u64 {
        let all = self.selectable().map(StoredItem::key).collect();
        self.freed_bytes_of(&all)
    }

    pub fn freed_bytes_of(&self, selected: &HashSet<ItemKey>) -> u64 {
        let going = self.going(selected);
        let going_ids: HashSet<(&str, u64)> = going
            .iter()
            .filter(|item| item.kind == Kind::Image)
            .map(|item| (item.place.as_str(), item.id))
            .collect();
        let still_used: HashSet<(&str, &str)> = self
            .entries
            .iter()
            .map(|entry| &entry.item)
            .filter(|item| item.kind == Kind::Image)
            .filter(|item| !going_ids.contains(&(item.place.as_str(), item.id)))
            .flat_map(blob_keys)
            .collect();
        let mut freed_blobs = HashSet::new();
        let mut freed = 0;
        for item in going {
            if item.kind != Kind::Image {
                freed += item.known_bytes();
                continue;
            }
            for blob in &item.blobs {
                let key = (item.place.as_str(), blob.digest.as_str());
                if !still_used.contains(&key) && freed_blobs.insert(key) {
                    freed += blob.bytes;
                }
            }
        }
        freed
    }
}

fn blob_keys(item: &StoredItem) -> impl Iterator<Item = (&str, &str)> {
    item.blobs
        .iter()
        .map(|blob| (item.place.as_str(), blob.digest.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Blob;

    fn entry(kind: Kind, bytes: u64, blobs: &[(&str, u64)], refused: bool) -> PlanEntry {
        PlanEntry {
            item: StoredItem {
                kind,
                place: "tool".into(),
                id: bytes,
                name: format!("sha256:{bytes}"),
                bytes: Some(bytes),
                created_at: 0,
                tags: vec![],
                parts: vec![],
                blobs: blobs
                    .iter()
                    .map(|(digest, bytes)| Blob {
                        digest: digest.to_string(),
                        bytes: *bytes,
                    })
                    .collect(),
                latest: false,
            },
            refusal: refused.then(|| Refusal {
                rule: Rule::NewestKept,
                detail: String::new(),
            }),
        }
    }

    #[test]
    fn a_plan_frees_a_layer_once_and_never_a_layer_a_kept_image_still_uses() {
        let plan = CleanupPlan {
            entries: vec![
                entry(Kind::Release, 50, &[], false),
                entry(Kind::Release, 999, &[], true),
                entry(Kind::Image, 500, &[("base", 400), ("old-a", 100)], false),
                entry(Kind::Image, 430, &[("base", 400), ("old-b", 30)], false),
                entry(Kind::Image, 407, &[("base", 400), ("new", 7)], true),
            ],
            ..CleanupPlan::default()
        };
        assert_eq!(plan.freed_bytes(), 50 + 100 + 30);
        assert_eq!(plan.to_delete().count(), 3);
    }

    #[test]
    fn a_part_goes_only_when_every_image_that_points_at_it_is_selected() {
        let image = |id: u64, parts: &[&str]| {
            let mut entry = entry(Kind::Image, id, &[], false);
            entry.item.tags = vec![format!("v{id}")];
            entry.item.parts = parts.iter().map(|part| part.to_string()).collect();
            entry
        };
        let plan = CleanupPlan {
            entries: vec![
                image(1, &["sha256:10", "sha256:30"]),
                image(2, &["sha256:20", "sha256:30"]),
                entry(Kind::Image, 10, &[("only-1", 5)], false),
                entry(Kind::Image, 20, &[("only-2", 7)], false),
                entry(Kind::Image, 30, &[("shared", 100)], false),
            ],
            ..CleanupPlan::default()
        };
        let key = |id| ItemKey {
            kind: Kind::Image,
            place: "tool".into(),
            id,
        };
        let ids = |selected: &[u64]| -> Vec<u64> {
            let selected = selected.iter().map(|id| key(*id)).collect();
            plan.going(&selected).iter().map(|item| item.id).collect()
        };
        assert_eq!(ids(&[1]), vec![1, 10]);
        assert_eq!(ids(&[1, 2]), vec![1, 2, 10, 20, 30]);
        assert_eq!(plan.freed_bytes_of(&[key(1)].into()), 5);
        assert_eq!(plan.freed_bytes(), 112);
        assert_eq!(plan.selectable().count(), 2);
    }

    #[test]
    fn every_rule_has_its_own_name() {
        let rules = [
            Rule::NoRule,
            Rule::TooYoung,
            Rule::NewestKept,
            Rule::Pinned,
            Rule::Latest,
            Rule::PartOfKeptImage,
            Rule::PartWithoutParent,
            Rule::ChangedSincePlan,
            Rule::NotSelected,
            Rule::WrongAccount,
            Rule::FactsUnavailable,
        ];
        let names: HashSet<&str> = rules.iter().map(|rule| rule.name()).collect();
        assert_eq!(names.len(), rules.len());
        for rule in rules {
            assert_eq!(
                serde_json::to_string(&rule).unwrap(),
                format!("\"{}\"", rule.name())
            );
        }
    }
}
