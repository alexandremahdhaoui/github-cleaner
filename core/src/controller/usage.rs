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

use crate::types::{Kind, ScanSnapshot, StoredItem, UsageNode};

pub fn place_name(account: &str, item: &StoredItem) -> String {
    match item.kind {
        Kind::Image => format!("ghcr.io/{account}/{}", item.place),
        _ => item.place.clone(),
    }
}

pub fn usage_by_place(snapshot: &ScanSnapshot) -> Vec<UsageNode> {
    grouped(snapshot, |item| {
        (
            place_name(&snapshot.account, item),
            item.kind.label().to_string(),
        )
    })
}

pub fn usage_by_kind(snapshot: &ScanSnapshot) -> Vec<UsageNode> {
    grouped(snapshot, |item| {
        (
            item.kind.label().to_string(),
            place_name(&snapshot.account, item),
        )
    })
}

fn grouped(
    snapshot: &ScanSnapshot,
    names: impl Fn(&StoredItem) -> (String, String),
) -> Vec<UsageNode> {
    let mut groups: BTreeMap<String, BTreeMap<String, Vec<&StoredItem>>> = BTreeMap::new();
    for item in &snapshot.items {
        let (outer, inner) = names(item);
        groups
            .entry(outer)
            .or_default()
            .entry(inner)
            .or_default()
            .push(item);
    }
    let mut nodes: Vec<UsageNode> = groups
        .into_iter()
        .map(|(outer, inner)| {
            let mut children: Vec<UsageNode> = inner
                .into_iter()
                .map(|(name, items)| leaf(name, &items))
                .collect();
            biggest_first(&mut children);
            UsageNode {
                name: outer,
                bytes: children.iter().map(|c| c.bytes).sum(),
                items: children.iter().map(|c| c.items).sum(),
                unsized_items: children.iter().map(|c| c.unsized_items).sum(),
                children,
            }
        })
        .collect();
    biggest_first(&mut nodes);
    nodes
}

fn leaf(name: String, items: &[&StoredItem]) -> UsageNode {
    UsageNode {
        name,
        bytes: StoredItem::stored_bytes(items.iter().copied()),
        items: items.len(),
        unsized_items: items.iter().filter(|i| i.bytes.is_none()).count(),
        children: vec![],
    }
}

fn biggest_first(nodes: &mut [UsageNode]) {
    nodes.sort_by(|a, b| (b.bytes, b.items, &a.name).cmp(&(a.bytes, a.items, &b.name)));
}

#[cfg(test)]
mod tests {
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

    fn snapshot() -> ScanSnapshot {
        ScanSnapshot {
            account: "octo".into(),
            items: vec![
                item(Kind::Release, "small", Some(5)),
                item(Kind::Release, "big", Some(70)),
                item(Kind::ActionsCache, "big", Some(30)),
                item(Kind::Image, "big", None),
            ],
            ..ScanSnapshot::default()
        }
    }

    #[test]
    fn usage_by_place_puts_the_biggest_place_first_and_sums_its_kinds() {
        let nodes = usage_by_place(&snapshot());
        let top: Vec<(&str, u64, usize)> = nodes
            .iter()
            .map(|n| (n.name.as_str(), n.bytes, n.items))
            .collect();
        assert_eq!(
            top,
            vec![("big", 100, 2), ("small", 5, 1), ("ghcr.io/octo/big", 0, 1)]
        );
        let kinds: Vec<&str> = nodes[0].children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(kinds, vec!["releases", "Actions caches"]);
    }

    #[test]
    fn an_image_of_unknown_size_is_counted_and_marked_as_unsized() {
        let nodes = usage_by_kind(&snapshot());
        let images = nodes.iter().find(|n| n.name == "image versions").unwrap();
        assert_eq!(
            (images.items, images.unsized_items, images.bytes),
            (1, 1, 0)
        );
    }
}
