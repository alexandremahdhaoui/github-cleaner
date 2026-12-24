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

use std::collections::HashMap;

use super::pins::pinned_by;
use crate::types::{CleanRule, Kind, PinText, PlanEntry, Policy, Refusal, Rule, StoredItem};

const SECONDS_PER_DAY: i64 = 86_400;

pub struct GuardController {
    policy: Policy,
}

impl GuardController {
    pub fn new(policy: Policy) -> Self {
        Self { policy }
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    pub fn judge(&self, pins: &[PinText], now: i64, listing: &[StoredItem]) -> Vec<PlanEntry> {
        self.judge_with(pins, now, listing, &HashMap::new())
    }

    pub fn judge_with(
        &self,
        pins: &[PinText],
        now: i64,
        listing: &[StoredItem],
        already_refused: &HashMap<u64, Refusal>,
    ) -> Vec<PlanEntry> {
        let Some(first) = listing.first() else {
            return vec![];
        };
        let verdicts = match self.policy.rule_for(first.kind, &first.place) {
            Some(rule) => verdicts(rule, pins, now, listing, already_refused),
            None => vec![
                Some(refuse(
                    Rule::NoRule,
                    format!(
                        "the config holds no rule for the {} of {}",
                        first.kind.label(),
                        first.place
                    ),
                ));
                listing.len()
            ],
        };
        listing
            .iter()
            .cloned()
            .zip(verdicts)
            .map(|(item, refusal)| PlanEntry { item, refusal })
            .collect()
    }
}

fn verdicts(
    rule: &CleanRule,
    pins: &[PinText],
    now: i64,
    listing: &[StoredItem],
    already_refused: &HashMap<u64, Refusal>,
) -> Vec<Option<Refusal>> {
    let mut verdicts: Vec<Option<Refusal>> = vec![None; listing.len()];
    let mut ranked: Vec<usize> = (0..listing.len())
        .filter(|index| !is_part(&listing[*index]))
        .collect();
    ranked.sort_by_key(|index| {
        let item = &listing[*index];
        (
            std::cmp::Reverse(item.created_at),
            std::cmp::Reverse(item.id),
        )
    });
    for (rank, index) in ranked.into_iter().enumerate() {
        verdicts[index] = own_refusal(rule, pins, now, &listing[index], rank);
    }
    for (index, item) in listing.iter().enumerate() {
        if is_part(item) {
            verdicts[index] = pin_refusal(pins, item);
        }
        if let Some(refusal) = already_refused.get(&item.id) {
            verdicts[index] = Some(refusal.clone());
        }
    }
    while let Some((index, refusal)) = next_parent_refusal(listing, &verdicts) {
        verdicts[index] = Some(refusal);
    }
    verdicts
}

fn is_part(item: &StoredItem) -> bool {
    item.is_image_part()
}

fn own_refusal(
    rule: &CleanRule,
    pins: &[PinText],
    now: i64,
    item: &StoredItem,
    rank: usize,
) -> Option<Refusal> {
    let title = item.title();
    if item.latest {
        let detail = match item.kind {
            Kind::Image => "this image carries the tag latest".to_string(),
            _ => format!("GitHub marks {title} as the latest release"),
        };
        return Some(refuse(Rule::Latest, detail));
    }
    if let Some(refusal) = pin_refusal(pins, item) {
        return Some(refusal);
    }
    if rank < rule.keep_newest as usize {
        return Some(refuse(
            Rule::NewestKept,
            format!(
                "{title} is number {} of the newest {} that the rule keeps",
                rank + 1,
                rule.keep_newest
            ),
        ));
    }
    let age = now - item.created_at;
    if age < i64::from(rule.max_age_days) * SECONDS_PER_DAY {
        return Some(refuse(
            Rule::TooYoung,
            format!(
                "{title} is {} days old and the rule keeps {} days",
                age.div_euclid(SECONDS_PER_DAY),
                rule.max_age_days
            ),
        ));
    }
    None
}

fn pin_refusal(pins: &[PinText], item: &StoredItem) -> Option<Refusal> {
    pinned_by(pins, item).map(|hit| {
        refuse(
            Rule::Pinned,
            format!("{} appears in {}", hit.word, hit.source),
        )
    })
}

fn next_parent_refusal(
    listing: &[StoredItem],
    verdicts: &[Option<Refusal>],
) -> Option<(usize, Refusal)> {
    listing.iter().enumerate().find_map(|(index, item)| {
        if item.kind != Kind::Image || verdicts[index].is_some() {
            return None;
        }
        let parents: Vec<usize> = (0..listing.len())
            .filter(|parent| listing[*parent].parts.contains(&item.name))
            .collect();
        if let Some(kept) = parents.iter().find(|parent| verdicts[**parent].is_some()) {
            let detail = format!("the kept image {} points at it", listing[*kept].title());
            return Some((index, refuse(Rule::PartOfKeptImage, detail)));
        }
        if is_part(item) && parents.is_empty() {
            let detail = "no tagged image in this listing points at it".to_string();
            return Some((index, refuse(Rule::PartWithoutParent, detail)));
        }
        None
    })
}

fn refuse(rule: Rule, detail: String) -> Refusal {
    Refusal { rule, detail }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000 * SECONDS_PER_DAY;

    fn item(kind: Kind, id: u64, age_days: i64, tags: &[&str], parts: &[&str]) -> StoredItem {
        StoredItem {
            kind,
            place: "tool".into(),
            id,
            name: match kind {
                Kind::Image => format!("sha256:{id:02}"),
                _ => format!("item-{id}"),
            },
            bytes: Some(10),
            created_at: NOW - age_days * SECONDS_PER_DAY,
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            parts: parts.iter().map(|part| part.to_string()).collect(),
            blobs: vec![],
            latest: false,
        }
    }

    fn release(id: u64, age_days: i64, tag: &str) -> StoredItem {
        item(Kind::Release, id, age_days, &[tag], &[])
    }

    fn guard(kind: Kind, max_age_days: u32, keep_newest: u32) -> GuardController {
        GuardController::new(
            Policy::new(vec![CleanRule {
                kind,
                place: "tool".into(),
                max_age_days,
                keep_newest,
            }])
            .unwrap(),
        )
    }

    fn pin(text: &str) -> Vec<PinText> {
        vec![PinText {
            source: "/pins/factory.yaml".into(),
            text: text.into(),
        }]
    }

    fn rules(entries: &[PlanEntry]) -> Vec<Option<&'static str>> {
        entries
            .iter()
            .map(|entry| entry.refusal.as_ref().map(|refusal| refusal.rule.name()))
            .collect()
    }

    #[test]
    fn every_guard_rule_refuses_by_name() {
        struct Row {
            name: &'static str,
            guard: GuardController,
            pins: Vec<PinText>,
            listing: Vec<StoredItem>,
            expected: Vec<Option<&'static str>>,
        }
        let latest_release = StoredItem {
            latest: true,
            ..release(1, 500, "v9")
        };
        let latest_image = StoredItem {
            latest: true,
            ..item(Kind::Image, 1, 500, &["v9", "latest"], &["sha256:02"])
        };
        let rows = [
            Row {
                name: "a place the config does not name is never cleaned",
                guard: guard(Kind::Image, 30, 1),
                pins: vec![],
                listing: vec![release(1, 900, "v1"), release(2, 800, "v2")],
                expected: vec![Some("no-rule"), Some("no-rule")],
            },
            Row {
                name: "the newest are kept, then the young, and only the old remain",
                guard: guard(Kind::Release, 30, 2),
                pins: vec![],
                listing: vec![
                    release(1, 400, "v1"),
                    release(2, 20, "v2"),
                    release(3, 10, "v3"),
                    release(4, 1, "v4"),
                    release(5, 31, "v0"),
                ],
                expected: vec![
                    None,
                    Some("too-young"),
                    Some("newest-kept"),
                    Some("newest-kept"),
                    None,
                ],
            },
            Row {
                name: "a pinned release is kept however old it is",
                guard: guard(Kind::Release, 30, 1),
                pins: pin("forge: v0.50.10\n"),
                listing: vec![
                    release(1, 300, "v0.50.10"),
                    release(2, 200, "v0.50.1"),
                    release(3, 5, "v0.51.0"),
                ],
                expected: vec![Some("pinned"), None, Some("newest-kept")],
            },
            Row {
                name: "the latest release is kept",
                guard: guard(Kind::Release, 30, 1),
                pins: vec![],
                listing: vec![latest_release, release(2, 5, "v10"), release(3, 400, "v8")],
                expected: vec![Some("latest"), Some("newest-kept"), None],
            },
            Row {
                name: "an image tagged latest is kept with its parts",
                guard: guard(Kind::Image, 30, 1),
                pins: vec![],
                listing: vec![
                    latest_image,
                    item(Kind::Image, 2, 500, &[], &[]),
                    item(Kind::Image, 3, 1, &["v10"], &[]),
                ],
                expected: vec![
                    Some("latest"),
                    Some("part-of-kept-image"),
                    Some("newest-kept"),
                ],
            },
            Row {
                name: "only tagged images are ranked and a part follows its image",
                guard: guard(Kind::Image, 30, 2),
                pins: vec![],
                listing: vec![
                    item(Kind::Image, 10, 100, &["v3"], &["sha256:11", "sha256:12"]),
                    item(Kind::Image, 11, 100, &[], &[]),
                    item(Kind::Image, 12, 100, &[], &[]),
                    item(Kind::Image, 20, 200, &["v2"], &["sha256:21", "sha256:22"]),
                    item(Kind::Image, 21, 200, &[], &[]),
                    item(Kind::Image, 22, 200, &[], &[]),
                    item(Kind::Image, 30, 300, &["v1"], &["sha256:31", "sha256:32"]),
                    item(Kind::Image, 31, 300, &[], &[]),
                    item(Kind::Image, 32, 300, &[], &[]),
                ],
                expected: vec![
                    Some("newest-kept"),
                    Some("part-of-kept-image"),
                    Some("part-of-kept-image"),
                    Some("newest-kept"),
                    Some("part-of-kept-image"),
                    Some("part-of-kept-image"),
                    None,
                    None,
                    None,
                ],
            },
            Row {
                name: "a part shared by a kept image and a planned image is kept",
                guard: guard(Kind::Image, 30, 1),
                pins: vec![],
                listing: vec![
                    item(Kind::Image, 10, 5, &["v2"], &["sha256:50"]),
                    item(Kind::Image, 20, 300, &["v1"], &["sha256:50", "sha256:51"]),
                    item(Kind::Image, 50, 300, &[], &[]),
                    item(Kind::Image, 51, 300, &[], &[]),
                ],
                expected: vec![Some("newest-kept"), None, Some("part-of-kept-image"), None],
            },
            Row {
                name: "a version with no tag and no parent is never deleted alone",
                guard: guard(Kind::Image, 30, 1),
                pins: vec![],
                listing: vec![
                    item(Kind::Image, 10, 5, &["v2"], &[]),
                    item(Kind::Image, 60, 900, &[], &[]),
                ],
                expected: vec![Some("newest-kept"), Some("part-without-parent")],
            },
            Row {
                name: "a part pinned by its digest keeps no parent but stays itself",
                guard: guard(Kind::Image, 30, 1),
                pins: pin("image: forge@sha256:71\n"),
                listing: vec![
                    item(Kind::Image, 10, 5, &["v2"], &[]),
                    item(Kind::Image, 70, 300, &["v1"], &["sha256:71", "sha256:72"]),
                    item(Kind::Image, 71, 300, &[], &[]),
                    item(Kind::Image, 72, 300, &[], &[]),
                ],
                expected: vec![Some("newest-kept"), None, Some("pinned"), None],
            },
            Row {
                name: "a tagged image that a kept index points at is kept",
                guard: guard(Kind::Image, 30, 1),
                pins: vec![],
                listing: vec![
                    item(Kind::Image, 10, 5, &["v2"], &["sha256:80"]),
                    item(Kind::Image, 80, 300, &["v2-amd64"], &["sha256:81"]),
                    item(Kind::Image, 81, 300, &[], &[]),
                ],
                expected: vec![
                    Some("newest-kept"),
                    Some("part-of-kept-image"),
                    Some("part-of-kept-image"),
                ],
            },
        ];
        for row in rows {
            let entries = row.guard.judge(&row.pins, NOW, &row.listing);
            assert_eq!(rules(&entries), row.expected, "{}", row.name);
            let items: Vec<&StoredItem> = entries.iter().map(|entry| &entry.item).collect();
            assert_eq!(
                items,
                row.listing.iter().collect::<Vec<_>>(),
                "{}",
                row.name
            );
        }
    }

    #[test]
    fn a_refusal_says_which_fact_kept_the_item() {
        let entries = guard(Kind::Release, 30, 1).judge(
            &pin("forge: v0.50.10"),
            NOW,
            &[
                release(1, 300, "v0.50.10"),
                release(2, 1, "v0.60.0"),
                release(3, 12, "v0.59.0"),
            ],
        );
        let details: Vec<&str> = entries
            .iter()
            .map(|entry| entry.refusal.as_ref().unwrap().detail.as_str())
            .collect();
        assert_eq!(
            details,
            vec![
                "v0.50.10 appears in /pins/factory.yaml",
                "v0.60.0 is number 1 of the newest 1 that the rule keeps",
                "v0.59.0 is 12 days old and the rule keeps 30 days",
            ]
        );
    }

    #[test]
    fn an_item_dated_in_the_future_counts_as_young() {
        let entries = guard(Kind::Release, 30, 1).judge(
            &[],
            NOW,
            &[release(1, -400, "v2"), release(2, -300, "v1")],
        );
        assert_eq!(
            rules(&entries),
            vec![Some("newest-kept"), Some("too-young")]
        );
    }

    #[test]
    fn an_empty_listing_gives_an_empty_verdict() {
        assert!(guard(Kind::Release, 30, 1).judge(&[], NOW, &[]).is_empty());
    }
}
