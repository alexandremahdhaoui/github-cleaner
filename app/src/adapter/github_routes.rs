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

use anyhow::{bail, Result};
use ghc_core::types::Kind;

pub const PAGE_SIZE: usize = 100;

pub fn repos(page: usize) -> String {
    format!("/user/repos?affiliation=owner&per_page={PAGE_SIZE}&page={page}")
}

pub fn images(page: usize) -> String {
    format!("/user/packages?package_type=container&per_page={PAGE_SIZE}&page={page}")
}

pub fn list(account: &str, kind: Kind, place: &str, page: usize) -> Result<String> {
    let query = format!("per_page={PAGE_SIZE}&page={page}");
    Ok(match kind {
        Kind::Release => format!("{}/releases?{query}", repo(account, place)?),
        Kind::ActionsCache => format!("{}/actions/caches?{query}", repo(account, place)?),
        Kind::ActionsArtifact => format!("{}/actions/artifacts?{query}", repo(account, place)?),
        Kind::Image => format!("{}/versions?{query}", image(place)?),
    })
}

pub fn delete(account: &str, kind: Kind, place: &str, id: u64) -> Result<String> {
    if id == 0 {
        bail!("refusing to delete the id 0 in {place}: GitHub ids start at 1");
    }
    Ok(match kind {
        Kind::Release => format!("{}/releases/{id}", repo(account, place)?),
        Kind::ActionsCache => format!("{}/actions/caches/{id}", repo(account, place)?),
        Kind::ActionsArtifact => format!("{}/actions/artifacts/{id}", repo(account, place)?),
        Kind::Image => format!("{}/versions/{id}", image(place)?),
    })
}

pub const RATE_LIMIT: &str = "/rate_limit";

pub fn latest_release(account: &str, place: &str) -> Result<String> {
    Ok(format!("{}/releases/latest", repo(account, place)?))
}

pub fn registry_token(account: &str, image: &str) -> Result<String> {
    Ok(format!(
        "https://ghcr.io/token?scope=repository:{}/{}:pull",
        segment("account", &account.to_lowercase())?,
        image_path(image)?
    ))
}

pub fn registry_manifest(account: &str, image: &str, digest: &str) -> Result<String> {
    let hex = digest.strip_prefix("sha256:").unwrap_or("");
    if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("refusing the digest {digest:?}: a digest is sha256 and hex digits");
    }
    Ok(format!(
        "https://ghcr.io/v2/{}/{}/manifests/{digest}",
        segment("account", &account.to_lowercase())?,
        image_path(image)?
    ))
}

fn repo(account: &str, place: &str) -> Result<String> {
    Ok(format!(
        "/repos/{}/{}",
        segment("account", account)?,
        segment("repo", place)?
    ))
}

fn image(place: &str) -> Result<String> {
    Ok(format!(
        "/user/packages/container/{}",
        image_path(place)?.replace('/', "%2F")
    ))
}

fn image_path(image: &str) -> Result<String> {
    let parts: Result<Vec<&str>> = image.split('/').map(|p| segment("image", p)).collect();
    Ok(parts?.join("/"))
}

fn segment<'a>(what: &str, name: &'a str) -> Result<&'a str> {
    let plain = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if name.is_empty() || !plain || name.chars().all(|c| c == '.') {
        bail!("refusing the {what} name {name:?}: a name holds letters, digits, dash, underscore and dot only");
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_lists_from_its_own_route() {
        let routes: Vec<String> = Kind::ALL
            .into_iter()
            .map(|kind| list("octo", kind, "tool", 2).unwrap())
            .collect();
        assert_eq!(
            routes,
            vec![
                "/repos/octo/tool/releases?per_page=100&page=2",
                "/user/packages/container/tool/versions?per_page=100&page=2",
                "/repos/octo/tool/actions/caches?per_page=100&page=2",
                "/repos/octo/tool/actions/artifacts?per_page=100&page=2",
            ]
        );
    }

    #[test]
    fn an_image_name_with_a_slash_is_encoded_for_github_and_kept_for_the_registry() {
        assert_eq!(
            list("octo", Kind::Image, "group/tool", 1).unwrap(),
            "/user/packages/container/group%2Ftool/versions?per_page=100&page=1"
        );
        assert_eq!(
            registry_manifest("Octo", "group/tool", "sha256:ab12").unwrap(),
            "https://ghcr.io/v2/octo/group/tool/manifests/sha256:ab12"
        );
    }

    #[test]
    fn a_delete_route_names_one_release_image_version_cache_or_artifact_and_nothing_else() {
        let routes: Vec<String> = Kind::ALL
            .into_iter()
            .map(|kind| delete("octo", kind, "tool", 42).unwrap())
            .collect();
        assert_eq!(
            routes,
            vec![
                "/repos/octo/tool/releases/42",
                "/user/packages/container/tool/versions/42",
                "/repos/octo/tool/actions/caches/42",
                "/repos/octo/tool/actions/artifacts/42",
            ]
        );
        for route in &routes {
            for banned in ["/git/", "/branches", "/tags", "/contents", "?", "#", ".."] {
                assert!(!route.contains(banned), "{route} holds {banned}");
            }
            let last = route.rsplit('/').next().unwrap();
            assert_eq!(last, "42", "{route} must end in the item id");
        }
    }

    #[test]
    fn a_delete_of_the_id_zero_or_of_a_strange_name_is_refused() {
        for kind in Kind::ALL {
            assert!(delete("octo", kind, "tool", 0).is_err());
            for name in [
                "",
                "..",
                "a/../b",
                "a?b",
                "a b",
                "a%2Fb",
                "a#b",
                "tool/releases",
            ] {
                let refused = delete("octo", kind, name, 42).is_err();
                let nested_image = kind == Kind::Image && name == "tool/releases";
                assert_eq!(refused, !nested_image, "{kind:?} {name:?}");
            }
            assert!(delete("oc/to", kind, "tool", 42).is_err() || kind == Kind::Image);
        }
        assert_eq!(
            delete("octo", Kind::Image, "tool/releases", 42).unwrap(),
            "/user/packages/container/tool%2Freleases/versions/42"
        );
    }

    #[test]
    fn a_name_that_could_change_the_route_is_refused() {
        for name in ["", "..", "a/../b", "a?b", "a b", "a%2Fb", "a#b"] {
            assert!(
                list("octo", Kind::Release, name, 1).is_err(),
                "repo {name:?}"
            );
            assert!(
                list("octo", Kind::Image, name, 1).is_err(),
                "image {name:?}"
            );
        }
        assert!(registry_manifest("octo", "tool", "v1/../../x").is_err());
    }
}
