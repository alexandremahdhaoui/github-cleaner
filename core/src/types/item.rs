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

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Release,
    Image,
    ActionsCache,
    ActionsArtifact,
}

impl Kind {
    pub const ALL: [Kind; 4] = [
        Kind::Release,
        Kind::Image,
        Kind::ActionsCache,
        Kind::ActionsArtifact,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Release => "releases",
            Kind::Image => "image versions",
            Kind::ActionsCache => "Actions caches",
            Kind::ActionsArtifact => "Actions artifacts",
        }
    }

    pub fn lives_in_a_repo(self) -> bool {
        !matches!(self, Kind::Image)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredItem {
    pub kind: Kind,
    pub place: String,
    pub id: u64,
    pub name: String,
    pub bytes: Option<u64>,
    pub created_at: i64,
    pub tags: Vec<String>,
    pub parts: Vec<String>,
    pub blobs: Vec<Blob>,
    pub latest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blob {
    pub digest: String,
    pub bytes: u64,
}

impl Blob {
    pub fn unique_bytes<'a>(blobs: impl IntoIterator<Item = &'a Blob>) -> u64 {
        let mut seen = HashSet::new();
        blobs
            .into_iter()
            .filter(|blob| seen.insert(blob.digest.as_str()))
            .map(|blob| blob.bytes)
            .sum()
    }
}

impl StoredItem {
    pub fn is_image_part(&self) -> bool {
        self.kind == Kind::Image && self.tags.is_empty()
    }

    pub fn known_bytes(&self) -> u64 {
        self.bytes.unwrap_or(0)
    }

    pub fn stored_bytes<'a>(items: impl IntoIterator<Item = &'a StoredItem>) -> u64 {
        let (images, others): (Vec<&StoredItem>, Vec<&StoredItem>) =
            items.into_iter().partition(|item| item.kind == Kind::Image);
        let mut by_place: HashMap<&str, Vec<&Blob>> = HashMap::new();
        for image in images {
            by_place
                .entry(image.place.as_str())
                .or_default()
                .extend(&image.blobs);
        }
        let image_bytes: u64 = by_place.into_values().map(Blob::unique_bytes).sum();
        image_bytes + others.iter().map(|item| item.known_bytes()).sum::<u64>()
    }

    pub fn key(&self) -> ItemKey {
        ItemKey {
            kind: self.kind,
            place: self.place.clone(),
            id: self.id,
        }
    }

    pub fn title(&self) -> String {
        match self.tags.first() {
            Some(_) => self.tags.join(", "),
            None => self.name.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemKey {
    pub kind: Kind,
    pub place: String,
    pub id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePart {
    pub digest: String,
    pub blobs: Vec<Blob>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageLayout {
    pub digest: String,
    pub blobs: Vec<Blob>,
    pub parts: Vec<ImagePart>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepoInfo {
    pub name: String,
    pub private: bool,
    pub git_bytes: u64,
}
