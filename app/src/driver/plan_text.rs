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

use std::fmt::Write as _;

use ghc_core::controller::place_name;
use ghc_core::types::{CleanupPlan, PlanEntry, Policy, Rule};
use ghc_core::util::human_bytes;

use crate::util::{age_text, utc_minute};

fn is_part(entry: &PlanEntry) -> bool {
    entry.item.is_image_part()
}

fn entry_line(plan: &CleanupPlan, entry: &PlanEntry) -> String {
    let item = &entry.item;
    let size = human_bytes(item.known_bytes());
    let age = age_text(plan.made_at, item.created_at);
    match &entry.refusal {
        None => format!("  delete  {size:>9}  {}, {age} old", item.title()),
        Some(refusal) => format!(
            "  keep    {size:>9}  {}, {}: {}",
            item.title(),
            refusal.rule.name(),
            refusal.detail
        ),
    }
}

fn group_text(plan: &CleanupPlan, policy: &Policy, group: &[&PlanEntry]) -> String {
    let first = &group[0].item;
    let mut out = String::new();
    let rule = policy
        .rule_for(first.kind, &first.place)
        .map(|rule| {
            format!(
                "older than {} days, keep the newest {}",
                rule.max_age_days, rule.keep_newest
            )
        })
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "\n{}, {}. Rule: {rule}.",
        place_name(&plan.account, first),
        first.kind.label()
    );
    for entry in group.iter().filter(|entry| !is_part(entry)) {
        let _ = writeln!(out, "{}", entry_line(plan, entry));
    }
    let parts: Vec<&&PlanEntry> = group.iter().filter(|entry| is_part(entry)).collect();
    if !parts.is_empty() {
        let kept = parts.iter().filter(|part| part.refusal.is_some()).count();
        let _ = writeln!(
            out,
            "  {} parts go with their deleted images, {kept} parts stay with a kept image",
            parts.len() - kept
        );
    }
    out
}

pub fn render_plan_text(plan: &CleanupPlan, policy: &Policy) -> String {
    let no_rule = |entry: &&PlanEntry| {
        entry
            .refusal
            .as_ref()
            .is_some_and(|refusal| refusal.rule == Rule::NoRule)
    };
    let ruled: Vec<&PlanEntry> = plan.entries.iter().filter(|e| !no_rule(e)).collect();
    let unruled = plan.entries.len() - ruled.len();
    let kept = ruled.iter().filter(|entry| entry.refusal.is_some()).count();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Plan for {} from the scan of {}: {} items to delete, {} freed, {kept} kept by a guard.",
        plan.account,
        utc_minute(plan.scan_taken_at),
        plan.to_delete().count(),
        human_bytes(plan.freed_bytes())
    );
    for group in ruled.chunk_by(|a, b| (a.item.kind, &a.item.place) == (b.item.kind, &b.item.place))
    {
        out.push_str(&group_text(plan, policy, group));
    }
    let _ = writeln!(
        out,
        "\n{unruled} items sit in places with no rule in the config. ghc never cleans them."
    );
    out
}

#[cfg(test)]
mod tests {
    use ghc_core::types::{CleanRule, Kind, Refusal, StoredItem};

    use super::*;

    const DAY: i64 = 86_400;

    fn entry(
        kind: Kind,
        place: &str,
        tags: &[&str],
        age_days: i64,
        refusal: Option<(Rule, &str)>,
    ) -> PlanEntry {
        PlanEntry {
            item: StoredItem {
                kind,
                place: place.into(),
                id: 1,
                name: "sha256:aa".into(),
                bytes: Some(2_000_000),
                created_at: (1_000 - age_days) * DAY,
                tags: tags.iter().map(|tag| tag.to_string()).collect(),
                parts: vec![],
                blobs: vec![],
                latest: false,
            },
            refusal: refusal.map(|(rule, detail)| Refusal {
                rule,
                detail: detail.into(),
            }),
        }
    }

    #[test]
    fn the_plan_text_leads_with_the_totals_and_names_the_rule_of_every_kept_item() {
        let policy = Policy::new(vec![
            CleanRule {
                kind: Kind::Release,
                place: "tool".into(),
                max_age_days: 90,
                keep_newest: 1,
            },
            CleanRule {
                kind: Kind::Image,
                place: "tool".into(),
                max_age_days: 30,
                keep_newest: 2,
            },
        ])
        .unwrap();
        let plan = CleanupPlan {
            account: "octo".into(),
            scan_taken_at: 1_789_057_984,
            made_at: 1_000 * DAY,
            entries: vec![
                entry(
                    Kind::Release,
                    "other",
                    &["v1"],
                    900,
                    Some((Rule::NoRule, "")),
                ),
                entry(
                    Kind::Release,
                    "tool",
                    &["v3"],
                    2,
                    Some((Rule::NewestKept, "v3 is number 1 of the newest 1")),
                ),
                entry(Kind::Release, "tool", &["v2"], 200, None),
                entry(
                    Kind::Image,
                    "tool",
                    &["v9"],
                    3,
                    Some((Rule::Pinned, "v9 appears in /pins")),
                ),
                entry(
                    Kind::Image,
                    "tool",
                    &[],
                    3,
                    Some((Rule::PartOfKeptImage, "")),
                ),
                entry(Kind::Image, "tool", &["v8"], 400, None),
                entry(Kind::Image, "tool", &[], 400, None),
                entry(Kind::Image, "tool", &[], 400, None),
            ],
        };
        let text = render_plan_text(&plan, &policy);
        let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
        assert_eq!(
            lines,
            vec![
                "Plan for octo from the scan of 2026-09-10 16:33 UTC: 4 items to delete, 2.0 MB freed, 3 kept by a guard.",
                "tool, releases. Rule: older than 90 days, keep the newest 1.",
                "  keep       2.0 MB  v3, newest-kept: v3 is number 1 of the newest 1",
                "  delete     2.0 MB  v2, 200 days old",
                "ghcr.io/octo/tool, image versions. Rule: older than 30 days, keep the newest 2.",
                "  keep       2.0 MB  v9, pinned: v9 appears in /pins",
                "  delete     2.0 MB  v8, 400 days old",
                "  2 parts go with their deleted images, 1 parts stay with a kept image",
                "1 items sit in places with no rule in the config. ghc never cleans them.",
            ]
        );
    }
}
