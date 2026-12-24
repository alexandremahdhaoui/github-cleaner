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

use anyhow::{Context, Result};
use ghc_core::types::{Kind, RepoInfo, StoredItem};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct User {
    pub login: String,
}

#[derive(Deserialize)]
pub struct Repo {
    pub name: String,
    pub private: bool,
    pub size: u64,
}

impl Repo {
    pub fn into_info(self) -> RepoInfo {
        RepoInfo {
            name: self.name,
            private: self.private,
            git_bytes: self.size.saturating_mul(1024),
        }
    }
}

#[derive(Deserialize)]
pub struct Package {
    pub name: String,
}

#[derive(Deserialize)]
pub struct Asset {
    pub size: u64,
}

#[derive(Deserialize)]
pub struct RateLimit {
    pub resources: RateResources,
}

#[derive(Deserialize)]
pub struct RateResources {
    pub core: RateWindow,
}

#[derive(Deserialize)]
pub struct RateWindow {
    pub remaining: u64,
    pub reset: i64,
}

#[derive(Deserialize)]
pub struct Release {
    pub id: u64,
    pub tag_name: String,
    pub created_at: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Deserialize)]
pub struct Cache {
    pub id: u64,
    pub key: String,
    pub size_in_bytes: u64,
    pub created_at: String,
}

#[derive(Deserialize)]
pub struct Caches {
    pub actions_caches: Vec<Cache>,
}

#[derive(Deserialize)]
pub struct Artifact {
    pub id: u64,
    pub name: String,
    pub size_in_bytes: u64,
    pub created_at: String,
    pub expired: bool,
}

#[derive(Deserialize)]
pub struct Artifacts {
    pub artifacts: Vec<Artifact>,
}

#[derive(Deserialize, Default)]
pub struct Container {
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Deserialize, Default)]
pub struct Metadata {
    #[serde(default)]
    pub container: Container,
}

#[derive(Deserialize)]
pub struct Version {
    pub id: u64,
    pub name: String,
    pub created_at: String,
    #[serde(default)]
    pub metadata: Metadata,
}

pub trait Batch {
    type Row;
    fn rows(self) -> Vec<Self::Row>;
}

impl<T> Batch for Vec<T> {
    type Row = T;
    fn rows(self) -> Vec<T> {
        self
    }
}

impl Batch for Caches {
    type Row = Cache;
    fn rows(self) -> Vec<Cache> {
        self.actions_caches
    }
}

impl Batch for Artifacts {
    type Row = Artifact;
    fn rows(self) -> Vec<Artifact> {
        self.artifacts
    }
}

pub fn unix_seconds(text: &str) -> Result<i64> {
    let stamp: jiff::Timestamp = text
        .parse()
        .with_context(|| format!("parsing the time {text:?}"))?;
    Ok(stamp.as_second())
}

fn item(kind: Kind, place: &str, id: u64, name: String, created_at: &str) -> Result<StoredItem> {
    Ok(StoredItem {
        kind,
        place: place.to_string(),
        id,
        name,
        bytes: None,
        created_at: unix_seconds(created_at)?,
        tags: vec![],
        parts: vec![],
        blobs: vec![],
        latest: false,
    })
}

impl Release {
    pub fn into_item(self, place: &str, latest_id: Option<u64>) -> Result<StoredItem> {
        let bytes = self.assets.iter().map(|asset| asset.size).sum();
        let mut item = item(
            Kind::Release,
            place,
            self.id,
            self.tag_name.clone(),
            &self.created_at,
        )?;
        item.bytes = Some(bytes);
        item.tags = vec![self.tag_name];
        item.latest = latest_id == Some(self.id);
        Ok(item)
    }
}

impl Cache {
    pub fn into_item(self, place: &str) -> Result<StoredItem> {
        let mut item = item(
            Kind::ActionsCache,
            place,
            self.id,
            self.key,
            &self.created_at,
        )?;
        item.bytes = Some(self.size_in_bytes);
        Ok(item)
    }
}

impl Artifact {
    pub fn into_item(self, place: &str) -> Result<StoredItem> {
        let mut item = item(
            Kind::ActionsArtifact,
            place,
            self.id,
            self.name,
            &self.created_at,
        )?;
        item.bytes = Some(self.size_in_bytes);
        Ok(item)
    }
}

impl Version {
    pub fn into_item(self, place: &str) -> Result<StoredItem> {
        let mut item = item(Kind::Image, place, self.id, self.name, &self.created_at)?;
        item.latest = self.metadata.container.tags.iter().any(|t| t == "latest");
        item.tags = self.metadata.container.tags;
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_sums_its_files_and_knows_whether_github_marks_it_latest() {
        let release: Release = serde_json::from_str(
            r#"{"id":7,"tag_name":"v1.2.0","created_at":"2026-09-10T16:33:04Z",
                "assets":[{"size":100,"name":"a"},{"size":23,"name":"b"}],"draft":false}"#,
        )
        .unwrap();
        let item = release.into_item("tool", Some(7)).unwrap();
        assert_eq!(item.bytes, Some(123));
        assert_eq!(item.tags, vec!["v1.2.0"]);
        assert_eq!(item.created_at, 1_789_057_984);
        assert!(item.latest);
    }

    #[test]
    fn an_image_version_keeps_its_digest_as_name_and_its_tags() {
        let versions: Vec<Version> = serde_json::from_str(
            r#"[{"id":1,"name":"sha256:aa","created_at":"2026-09-10T16:33:44Z",
                 "metadata":{"package_type":"container","container":{"tags":["v2","latest"]}}},
                {"id":2,"name":"sha256:bb","created_at":"2026-09-10T16:33:38.500Z",
                 "metadata":{"package_type":"container","container":{"tags":[]}}}]"#,
        )
        .unwrap();
        let items: Vec<StoredItem> = versions
            .into_iter()
            .map(|v| v.into_item("tool").unwrap())
            .collect();
        assert_eq!(items[0].name, "sha256:aa");
        assert_eq!(items[0].tags, vec!["v2", "latest"]);
        assert!(items[0].latest);
        assert!(items[1].tags.is_empty() && !items[1].latest);
        assert_eq!(items[1].bytes, None);
    }

    #[test]
    fn a_cache_and_an_artifact_carry_the_size_github_reports() {
        let caches: Caches = serde_json::from_str(
            r#"{"total_count":1,"actions_caches":[{"id":3,"key":"toolchain-Linux-ab",
                "size_in_bytes":635000000,"created_at":"2026-12-09T23:25:21.123456Z","ref":"refs/heads/main"}]}"#,
        )
        .unwrap();
        let cache = caches.rows().remove(0).into_item("tool").unwrap();
        assert_eq!(
            (cache.kind, cache.bytes),
            (Kind::ActionsCache, Some(635_000_000))
        );
        let artifacts: Artifacts = serde_json::from_str(
            r#"{"total_count":1,"artifacts":[{"id":4,"name":"dist","size_in_bytes":9,
                "created_at":"2026-09-01T00:00:00Z","expired":false}]}"#,
        )
        .unwrap();
        let artifact = artifacts.rows().remove(0).into_item("tool").unwrap();
        assert_eq!(
            (artifact.kind, artifact.bytes),
            (Kind::ActionsArtifact, Some(9))
        );
    }

    #[test]
    fn a_time_that_is_not_a_time_is_refused_by_name() {
        let error = format!("{:#}", unix_seconds("yesterday").unwrap_err());
        assert!(error.contains("parsing the time \"yesterday\""));
    }
}
