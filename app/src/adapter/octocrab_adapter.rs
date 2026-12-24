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
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use ghc_core::port::{Inventory, PortError, Remover};
use ghc_core::types::{Kind, Removal, RepoInfo, RequestBudget, StoredItem};
use octocrab::Octocrab;
use serde::de::DeserializeOwned;
use tokio::runtime::Runtime;

use super::github_routes::{self as routes, PAGE_SIZE};
use super::github_wire::{
    Artifacts, Batch, Caches, Package, RateLimit, Release, Repo, User, Version,
};

pub struct OctocrabAdapter {
    runtime: Arc<Runtime>,
    github: Octocrab,
    account: String,
}

impl OctocrabAdapter {
    pub fn connect(runtime: Arc<Runtime>, token: String) -> Result<Self> {
        let (github, account) = runtime.block_on(async {
            let github = Octocrab::builder()
                .personal_token(token)
                .build()
                .context("building the GitHub client")?;
            let limit: RateLimit = github
                .get(routes::RATE_LIMIT, None::<&()>)
                .await
                .context("reading the GitHub request limit")?;
            if limit.resources.core.remaining == 0 {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs() as i64);
                bail!(
                    "GitHub allows no more API requests this hour. Run ghc again in {} minutes",
                    (limit.resources.core.reset - now + 59).max(60) / 60
                );
            }
            let user: User = github
                .get("/user", None::<&()>)
                .await
                .context("reading the account of the login from GitHub")?;
            anyhow::Ok((github, user.login))
        })?;
        Ok(Self {
            runtime,
            github,
            account,
        })
    }

    pub fn account_name(&self) -> &str {
        &self.account
    }

    async fn pages<B>(&self, route: impl Fn(usize) -> Result<String>) -> Result<Vec<B::Row>>
    where
        B: Batch + DeserializeOwned,
    {
        let mut rows = Vec::new();
        for page in 1.. {
            let route = route(page)?;
            let batch: B = self
                .github
                .get(&route, None::<&()>)
                .await
                .with_context(|| format!("reading {route}"))?;
            let batch = batch.rows();
            let last = batch.len() < PAGE_SIZE;
            rows.extend(batch);
            if last {
                break;
            }
        }
        Ok(rows)
    }

    async fn latest_release_id(&self, place: &str) -> Result<Option<u64>> {
        let route = routes::latest_release(&self.account, place)?;
        match self.github.get::<Release, _, ()>(&route, None).await {
            Ok(release) => Ok(Some(release.id)),
            Err(octocrab::Error::GitHub { source, .. })
                if source.status_code == http::StatusCode::NOT_FOUND =>
            {
                Ok(None)
            }
            Err(error) => Err(error).with_context(|| format!("reading {route}")),
        }
    }

    async fn list_items(&self, kind: Kind, place: &str) -> Result<Vec<StoredItem>> {
        let route = |page| routes::list(&self.account, kind, place, page);
        match kind {
            Kind::Release => {
                let releases = self.pages::<Vec<Release>>(route).await?;
                if releases.is_empty() {
                    return Ok(vec![]);
                }
                let latest = self.latest_release_id(place).await?;
                releases
                    .into_iter()
                    .map(|release| release.into_item(place, latest))
                    .collect()
            }
            Kind::ActionsCache => self
                .pages::<Caches>(route)
                .await?
                .into_iter()
                .map(|cache| cache.into_item(place))
                .collect(),
            Kind::ActionsArtifact => self
                .pages::<Artifacts>(route)
                .await?
                .into_iter()
                .filter(|artifact| !artifact.expired)
                .map(|artifact| artifact.into_item(place))
                .collect(),
            Kind::Image => self
                .pages::<Vec<Version>>(route)
                .await?
                .into_iter()
                .map(|version| version.into_item(place))
                .collect(),
        }
    }
}

impl OctocrabAdapter {
    async fn delete_item(&self, kind: Kind, place: &str, id: u64) -> Result<Removal> {
        let route = routes::delete(&self.account, kind, place, id)?;
        let response = self
            .github
            ._delete(route.as_str(), None::<&()>)
            .await
            .with_context(|| format!("sending DELETE {route}"))?;
        match octocrab::map_github_error(response).await {
            Ok(_) => Ok(Removal::Deleted),
            Err(octocrab::Error::GitHub { source, .. })
                if source.status_code == http::StatusCode::NOT_FOUND =>
            {
                Ok(Removal::Gone)
            }
            Err(error) => Err(error).with_context(|| format!("deleting {route}")),
        }
    }

    fn remove(&self, kind: Kind, place: &str, id: u64) -> Result<Removal, PortError> {
        Ok(self.runtime.block_on(self.delete_item(kind, place, id))?)
    }
}

impl Remover for OctocrabAdapter {
    fn delete_release(&self, repo: &str, id: u64) -> Result<Removal, PortError> {
        self.remove(Kind::Release, repo, id)
    }

    fn delete_image_version(&self, image: &str, id: u64) -> Result<Removal, PortError> {
        self.remove(Kind::Image, image, id)
    }

    fn delete_actions_cache(&self, repo: &str, id: u64) -> Result<Removal, PortError> {
        self.remove(Kind::ActionsCache, repo, id)
    }

    fn delete_actions_artifact(&self, repo: &str, id: u64) -> Result<Removal, PortError> {
        self.remove(Kind::ActionsArtifact, repo, id)
    }
}

impl Inventory for OctocrabAdapter {
    fn account(&self) -> Result<String, PortError> {
        Ok(self.account.clone())
    }

    fn requests_left(&self) -> Result<RequestBudget, PortError> {
        let limit: RateLimit = self
            .runtime
            .block_on(
                self.github
                    .get::<RateLimit, _, ()>(routes::RATE_LIMIT, None),
            )
            .with_context(|| format!("reading {}", routes::RATE_LIMIT))?;
        Ok(RequestBudget {
            remaining: limit.resources.core.remaining,
            resets_at: limit.resources.core.reset,
        })
    }

    fn repos(&self) -> Result<Vec<RepoInfo>, PortError> {
        let repos = self
            .runtime
            .block_on(self.pages::<Vec<Repo>>(|page| Ok(routes::repos(page))))?;
        Ok(repos.into_iter().map(Repo::into_info).collect())
    }

    fn images(&self) -> Result<Vec<String>, PortError> {
        let packages = self
            .runtime
            .block_on(self.pages::<Vec<Package>>(|page| Ok(routes::images(page))))?;
        Ok(packages.into_iter().map(|package| package.name).collect())
    }

    fn list(&self, kind: Kind, place: &str) -> Result<Vec<StoredItem>, PortError> {
        Ok(self.runtime.block_on(self.list_items(kind, place))?)
    }
}
