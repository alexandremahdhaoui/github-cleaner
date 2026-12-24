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

use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use ghc_core::port::{ImageRegistry, PortError};
use ghc_core::types::{Blob, ImageLayout, ImagePart};
use http::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION};
use octocrab::Octocrab;
use serde::Deserialize;
use tokio::runtime::Runtime;
use tokio::task::JoinSet;

use super::github_routes as routes;

const MANIFEST_TYPES: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";
const PARALLEL_READS: usize = 16;

#[derive(Deserialize)]
struct Token {
    token: String,
}

#[derive(Deserialize)]
struct WireBlob {
    digest: String,
    size: u64,
}

#[derive(Deserialize)]
struct Child {
    digest: String,
}

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    manifests: Vec<Child>,
    #[serde(default)]
    layers: Vec<WireBlob>,
    config: Option<WireBlob>,
}

impl Manifest {
    fn blobs(&self) -> Vec<Blob> {
        self.config
            .iter()
            .chain(&self.layers)
            .map(|blob| Blob {
                digest: blob.digest.clone(),
                bytes: blob.size,
            })
            .collect()
    }
}

#[derive(Clone)]
struct Reader {
    client: Octocrab,
    account: String,
    image: String,
    headers: HeaderMap,
}

impl Reader {
    async fn manifest(&self, digest: &str) -> Result<Manifest> {
        let route = routes::registry_manifest(&self.account, &self.image, digest)?;
        self.client
            .get_with_headers(&route, None::<&()>, Some(self.headers.clone()))
            .await
            .with_context(|| format!("reading {route}"))
    }

    async fn layout(&self, digest: String) -> Result<ImageLayout> {
        let top = self.manifest(&digest).await?;
        let mut parts = Vec::with_capacity(top.manifests.len());
        for child in &top.manifests {
            let part = self.manifest(&child.digest).await?;
            parts.push(ImagePart {
                digest: child.digest.clone(),
                blobs: part.blobs(),
            });
        }
        Ok(ImageLayout {
            digest,
            blobs: top.blobs(),
            parts,
        })
    }
}

pub struct RegistryAdapter {
    runtime: Arc<Runtime>,
    client: Octocrab,
    account: String,
}

impl RegistryAdapter {
    pub fn connect(runtime: Arc<Runtime>, account: String) -> Result<Self> {
        let client = runtime
            .block_on(async { Octocrab::builder().build() })
            .context("building the registry client")?;
        Ok(Self {
            runtime,
            client,
            account,
        })
    }

    async fn reader(&self, image: &str) -> Result<Reader> {
        let route = routes::registry_token(&self.account, image)?;
        let token: Token = self
            .client
            .get(&route, None::<&()>)
            .await
            .with_context(|| format!("asking ghcr.io for a pull token for {image}"))?;
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static(MANIFEST_TYPES));
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", token.token))
                .context("building the registry authorization header")?,
        );
        Ok(Reader {
            client: self.client.clone(),
            account: self.account.clone(),
            image: image.to_string(),
            headers,
        })
    }

    async fn read_layouts(&self, image: &str, digests: &[String]) -> Result<Vec<ImageLayout>> {
        if digests.is_empty() {
            return Ok(vec![]);
        }
        let reader = self.reader(image).await?;
        let mut layouts = Vec::with_capacity(digests.len());
        for chunk in digests.chunks(PARALLEL_READS) {
            let mut reads = JoinSet::new();
            for digest in chunk {
                let reader = reader.clone();
                let digest = digest.clone();
                reads.spawn(async move { reader.layout(digest).await });
            }
            while let Some(read) = reads.join_next().await {
                layouts.push(read.map_err(|e| anyhow!("a registry read stopped: {e}"))??);
            }
        }
        Ok(layouts)
    }
}

impl ImageRegistry for RegistryAdapter {
    fn layouts(&self, image: &str, digests: &[String]) -> Result<Vec<ImageLayout>, PortError> {
        Ok(self.runtime.block_on(self.read_layouts(image, digests))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_lists_its_parts_and_a_platform_image_lists_its_config_and_layers() {
        let index: Manifest = serde_json::from_str(
            r#"{"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json",
                "manifests":[{"digest":"sha256:aa","size":1694,"platform":{"os":"linux"}},
                             {"digest":"sha256:bb","size":1696}]}"#,
        )
        .unwrap();
        let digests: Vec<&str> = index.manifests.iter().map(|c| c.digest.as_str()).collect();
        assert_eq!(digests, vec!["sha256:aa", "sha256:bb"]);
        assert!(index.blobs().is_empty());

        let image: Manifest = serde_json::from_str(
            r#"{"schemaVersion":2,"config":{"digest":"sha256:cc","size":10},
                "layers":[{"digest":"sha256:dd","size":900},{"digest":"sha256:ee","size":90}]}"#,
        )
        .unwrap();
        assert!(image.manifests.is_empty());
        let blobs: Vec<(String, u64)> = image
            .blobs()
            .into_iter()
            .map(|blob| (blob.digest, blob.bytes))
            .collect();
        assert_eq!(
            blobs,
            vec![
                ("sha256:cc".to_string(), 10),
                ("sha256:dd".to_string(), 900),
                ("sha256:ee".to_string(), 90),
            ]
        );
    }
}
