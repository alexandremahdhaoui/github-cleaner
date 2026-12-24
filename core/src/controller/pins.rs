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

use crate::types::{Kind, PinText, StoredItem};

pub struct PinHit<'a> {
    pub word: String,
    pub source: &'a str,
}

pub fn pinned_by<'a>(pins: &'a [PinText], item: &StoredItem) -> Option<PinHit<'a>> {
    pin_words(item).into_iter().find_map(|word| {
        pins.iter()
            .find(|pin| holds_word(&pin.text, &word))
            .map(|pin| PinHit {
                word,
                source: &pin.source,
            })
    })
}

fn pin_words(item: &StoredItem) -> Vec<String> {
    let mut words = item.tags.clone();
    for tag in &item.tags {
        let Some(bare) = tag.strip_prefix('v') else {
            continue;
        };
        if bare.starts_with(|c: char| c.is_ascii_digit()) && bare.contains('.') {
            words.push(bare.to_string());
        }
    }
    if item.kind == Kind::Image {
        words.push(item.name.clone());
    }
    words
}

fn holds_word(text: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    text.match_indices(word).any(|(start, _)| {
        ends_a_word(text[..start].chars().next_back())
            && ends_a_word(text[start + word.len()..].chars().next())
    })
}

fn ends_a_word(neighbor: Option<char>) -> bool {
    neighbor.is_none_or(|c| !c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pinned(kind: Kind, name: &str, tags: &[&str], text: &str) -> Option<String> {
        let item = StoredItem {
            kind,
            place: "tool".into(),
            id: 1,
            name: name.into(),
            bytes: None,
            created_at: 0,
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            parts: vec![],
            blobs: vec![],
            latest: false,
        };
        let pins = [PinText {
            source: "/pins/factory.yaml".into(),
            text: text.into(),
        }];
        pinned_by(&pins, &item).map(|hit| format!("{} in {}", hit.word, hit.source))
    }

    #[test]
    fn a_tag_pins_only_as_a_whole_word() {
        let rows: [(&str, &str, bool); 9] = [
            ("v0.50.10", "forge: v0.50.10", true),
            ("v0.50.1", "forge: v0.50.10", false),
            ("v0.50.10", "We pin v0.50.10.", true),
            ("v0.45.38", "ghcr.io/octo/forge:v0.45.38\n", true),
            ("v0.45.38", "ghcr.io/octo/forge:v0.45.380", false),
            ("v0.45.38", "xv0.45.38", false),
            ("v0.50.10", "version = \"0.50.10\"", true),
            ("v0.50.10", "version = \"10.50.10\"", false),
            ("v2", "replicas: 2", false),
        ];
        for (tag, text, expected) in rows {
            let hit = pinned(Kind::Release, tag, &[tag], text);
            assert_eq!(hit.is_some(), expected, "tag {tag:?} in {text:?}: {hit:?}");
        }
    }

    #[test]
    fn an_image_version_is_pinned_by_its_digest_and_a_release_name_alone_never_pins() {
        assert_eq!(
            pinned(
                Kind::Image,
                "sha256:ab12",
                &[],
                "image: forge@sha256:ab12\n"
            )
            .as_deref(),
            Some("sha256:ab12 in /pins/factory.yaml")
        );
        assert!(pinned(Kind::Image, "sha256:ab12", &[], "forge@sha256:ab123").is_none());
        assert!(pinned(Kind::ActionsCache, "toolchain", &[], "toolchain").is_none());
    }
}
