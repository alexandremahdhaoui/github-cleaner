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

use ghc_core::controller::usage_by_place;
use std::collections::HashSet;

use ghc_core::types::{Kind, ScanSnapshot, StoredItem, UsageNode};
use ghc_core::util::human_bytes;

use crate::util::utc_minute;

pub fn count_text(node: &UsageNode) -> String {
    match node.unsized_items {
        0 => format!("{} items", node.items),
        unknown => format!("{} items, {unknown} of unknown size", node.items),
    }
}

fn image_parts_line(snapshot: &ScanSnapshot) -> Option<String> {
    let versions: Vec<&StoredItem> = snapshot
        .items
        .iter()
        .filter(|item| item.kind == Kind::Image)
        .collect();
    if versions.is_empty() {
        return None;
    }
    let pointed_at: HashSet<(&str, &str)> = versions
        .iter()
        .flat_map(|version| {
            version
                .parts
                .iter()
                .map(|part| (version.place.as_str(), part.as_str()))
        })
        .collect();
    let tagged = versions.iter().filter(|v| !v.tags.is_empty()).count();
    let parts = versions
        .iter()
        .filter(|v| v.tags.is_empty() && pointed_at.contains(&(v.place.as_str(), v.name.as_str())))
        .count();
    Some(format!(
        "Image versions: {tagged} have a tag, {parts} are parts of a tagged image, {} belong to no tagged image.",
        versions.len() - tagged - parts
    ))
}

pub fn render_scan_text(snapshot: &ScanSnapshot) -> String {
    let places = usage_by_place(snapshot);
    let total: u64 = places.iter().map(|place| place.bytes).sum();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} holds {} in {} items, scanned {}",
        snapshot.account,
        human_bytes(total),
        snapshot.items.len(),
        utc_minute(snapshot.taken_at)
    );
    for place in &places {
        let _ = writeln!(out, "\n{:>9}  {}", human_bytes(place.bytes), place.name);
        for kind in &place.children {
            let _ = writeln!(
                out,
                "           {:>9}  {}, {}",
                human_bytes(kind.bytes),
                kind.name,
                count_text(kind)
            );
        }
    }
    if let Some(line) = image_parts_line(snapshot) {
        let _ = writeln!(out, "\n{line}");
    }
    let git: u64 = snapshot.repos.iter().map(|repo| repo.git_bytes).sum();
    let _ = writeln!(
        out,
        "\nGit history takes {} in {} repos. ghc never cleans git history.",
        human_bytes(git),
        snapshot.repos.len()
    );
    for failure in &snapshot.failures {
        let _ = writeln!(out, "\nCould not read: {}", failure.reason);
    }
    out
}

#[cfg(test)]
mod tests {
    use ghc_core::types::{RepoInfo, ScanFailure};

    use super::*;

    fn item(kind: Kind, place: &str, bytes: Option<u64>) -> StoredItem {
        StoredItem {
            kind,
            place: place.into(),
            id: 1,
            name: "x".into(),
            bytes,
            created_at: 0,
            tags: vec![],
            parts: vec![],
            blobs: vec![],
            latest: false,
        }
    }

    #[test]
    fn the_scan_text_leads_with_the_total_and_lists_the_biggest_place_first() {
        let snapshot = ScanSnapshot {
            account: "octo".into(),
            taken_at: 1_789_057_984,
            repos: vec![RepoInfo {
                name: "tool".into(),
                private: false,
                git_bytes: 2_000_000,
            }],
            items: vec![
                item(Kind::ActionsCache, "tool", Some(1_500_000)),
                item(Kind::Release, "tool", Some(3_000_000_000)),
                item(Kind::Image, "tool", None),
            ],
            failures: vec![ScanFailure {
                kind: Kind::Release,
                place: "other".into(),
                reason: "listing the releases of other: HTTP 403".into(),
            }],
        };
        let text = render_scan_text(&snapshot);
        let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
        assert_eq!(
            lines,
            vec![
                "octo holds 3.0 GB in 3 items, scanned 2026-09-10 16:33 UTC",
                "   3.0 GB  tool",
                "              3.0 GB  releases, 1 items",
                "              1.5 MB  Actions caches, 1 items",
                "      0 B  ghcr.io/octo/tool",
                "                 0 B  image versions, 1 items, 1 of unknown size",
                "Image versions: 0 have a tag, 0 are parts of a tagged image, 1 belong to no tagged image.",
                "Git history takes 2.0 MB in 1 repos. ghc never cleans git history.",
                "Could not read: listing the releases of other: HTTP 403",
            ]
        );
    }
}
