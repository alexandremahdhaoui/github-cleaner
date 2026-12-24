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
use std::sync::Arc;

use thiserror::Error;

use crate::port::{ImageRegistry, Inventory, PortError};
use crate::types::{Blob, Kind, StoredItem};

#[derive(Debug, Error)]
pub enum PlaceError {
    #[error("listing the {kind} of {place}")]
    Listing {
        kind: &'static str,
        place: String,
        #[source]
        source: PortError,
    },
    #[error("reading the layout of the image {image} from its registry")]
    Layout {
        image: String,
        #[source]
        source: PortError,
    },
}

pub struct PlaceReader {
    inventory: Arc<dyn Inventory>,
    registry: Arc<dyn ImageRegistry>,
}

impl PlaceReader {
    pub fn new(inventory: Arc<dyn Inventory>, registry: Arc<dyn ImageRegistry>) -> Self {
        Self {
            inventory,
            registry,
        }
    }

    pub fn list(&self, kind: Kind, place: &str) -> Result<Vec<StoredItem>, PlaceError> {
        let items = self
            .inventory
            .list(kind, place)
            .map_err(|source| PlaceError::Listing {
                kind: kind.label(),
                place: place.to_string(),
                source,
            })?;
        if kind != Kind::Image {
            return Ok(items);
        }
        self.with_layouts(place, items)
    }

    fn with_layouts(
        &self,
        image: &str,
        mut versions: Vec<StoredItem>,
    ) -> Result<Vec<StoredItem>, PlaceError> {
        let tagged: Vec<String> = versions
            .iter()
            .filter(|version| !version.tags.is_empty())
            .map(|version| version.name.clone())
            .collect();
        let layouts =
            self.registry
                .layouts(image, &tagged)
                .map_err(|source| PlaceError::Layout {
                    image: image.to_string(),
                    source,
                })?;
        let mut part_blobs: HashMap<String, Vec<Blob>> = HashMap::new();
        let mut tagged_layouts: HashMap<String, (Vec<Blob>, Vec<String>, u64)> = HashMap::new();
        for layout in layouts {
            let whole = Blob::unique_bytes(
                layout
                    .blobs
                    .iter()
                    .chain(layout.parts.iter().flat_map(|part| &part.blobs)),
            );
            let mut parts = Vec::with_capacity(layout.parts.len());
            for part in layout.parts {
                parts.push(part.digest.clone());
                part_blobs.insert(part.digest, part.blobs);
            }
            tagged_layouts.insert(layout.digest, (layout.blobs, parts, whole));
        }
        for version in &mut versions {
            if let Some((blobs, parts, whole)) = tagged_layouts.remove(&version.name) {
                version.bytes = Some(whole);
                version.blobs = blobs;
                version.parts = parts;
            } else if let Some(blobs) = part_blobs.get(&version.name) {
                version.bytes = Some(Blob::unique_bytes(blobs));
                version.blobs = blobs.clone();
            }
        }
        Ok(versions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::{MockImageRegistry, MockInventory};
    use crate::types::{ImageLayout, ImagePart};
    use crate::util::error_chain;

    fn version(digest: &str, tags: &[&str]) -> StoredItem {
        StoredItem {
            kind: Kind::Image,
            place: "tool".into(),
            id: digest.len() as u64,
            name: digest.into(),
            bytes: None,
            created_at: 0,
            tags: tags.iter().map(|t| t.to_string()).collect(),
            parts: vec![],
            blobs: vec![],
            latest: false,
        }
    }

    fn blob(digest: &str, bytes: u64) -> Blob {
        Blob {
            digest: digest.into(),
            bytes,
        }
    }

    fn inventory(versions: Vec<StoredItem>) -> Arc<MockInventory> {
        let mut inventory = MockInventory::new();
        inventory
            .expect_list()
            .returning(move |_, _| Ok(versions.clone()));
        Arc::new(inventory)
    }

    #[test]
    fn a_tagged_image_gets_its_parts_and_a_layer_two_parts_share_counts_once() {
        let mut registry = MockImageRegistry::new();
        registry
            .expect_layouts()
            .withf(|image, digests| image == "tool" && digests == ["sha256:index".to_string()])
            .returning(|_, _| {
                Ok(vec![ImageLayout {
                    digest: "sha256:index".into(),
                    blobs: vec![],
                    parts: vec![
                        ImagePart {
                            digest: "sha256:amd".into(),
                            blobs: vec![blob("sha256:base", 400), blob("sha256:amd-bin", 500)],
                        },
                        ImagePart {
                            digest: "sha256:arm".into(),
                            blobs: vec![blob("sha256:base", 400), blob("sha256:arm-bin", 200)],
                        },
                    ],
                }])
            });
        let reader = PlaceReader::new(
            inventory(vec![
                version("sha256:index", &["v1"]),
                version("sha256:amd", &[]),
                version("sha256:arm", &[]),
                version("sha256:stray", &[]),
            ]),
            Arc::new(registry),
        );
        let versions = reader.list(Kind::Image, "tool").unwrap();
        let facts: Vec<(&str, Option<u64>, usize)> = versions
            .iter()
            .map(|v| (v.name.as_str(), v.bytes, v.parts.len()))
            .collect();
        assert_eq!(
            facts,
            vec![
                ("sha256:index", Some(1100), 2),
                ("sha256:amd", Some(900), 0),
                ("sha256:arm", Some(600), 0),
                ("sha256:stray", None, 0),
            ]
        );
        assert_eq!(StoredItem::stored_bytes(&versions), 1100);
    }

    #[test]
    fn a_registry_that_cannot_be_read_fails_the_whole_image_by_name() {
        let mut registry = MockImageRegistry::new();
        registry
            .expect_layouts()
            .returning(|_, _| Err("HTTP 401".into()));
        let reader = PlaceReader::new(
            inventory(vec![version("sha256:index", &["v1"])]),
            Arc::new(registry),
        );
        let error = reader.list(Kind::Image, "tool").unwrap_err();
        assert_eq!(
            error_chain(&error),
            "reading the layout of the image tool from its registry: HTTP 401"
        );
    }

    #[test]
    fn a_repo_kind_never_asks_the_registry() {
        let mut registry = MockImageRegistry::new();
        registry.expect_layouts().times(0);
        let mut inventory = MockInventory::new();
        inventory.expect_list().returning(|_, _| Ok(vec![]));
        let reader = PlaceReader::new(Arc::new(inventory), Arc::new(registry));
        assert!(reader.list(Kind::Release, "repo").unwrap().is_empty());
    }
}
