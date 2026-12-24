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

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use ghc_core::port::{PortError, SnapshotStore};
use ghc_core::types::{CleanupPlan, ScanSnapshot};
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::util::utc_file_stamp;

pub struct SnapshotFileAdapter {
    scans: PathBuf,
    plans: PathBuf,
}

impl SnapshotFileAdapter {
    pub fn new(state_dir: &Path) -> Self {
        Self {
            scans: state_dir.join("scans"),
            plans: state_dir.join("plans"),
        }
    }
}

fn save<T: Serialize>(dir: &Path, name: String, value: &T) -> Result<String> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(name);
    let text = serde_json::to_string_pretty(value)
        .with_context(|| format!("encoding {}", path.display()))?;
    std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    Ok(path.display().to_string())
}

fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

fn newest_scan_file(dir: &Path) -> Result<Option<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("listing {}", dir.display())),
    };
    let mut newest: Option<PathBuf> = None;
    for entry in entries {
        let path = entry
            .with_context(|| format!("listing {}", dir.display()))?
            .path();
        let name = path.file_name().and_then(|name| name.to_str());
        let is_scan = name.is_some_and(|name| name.starts_with("scan-") && name.ends_with(".json"));
        if is_scan && newest.as_ref().is_none_or(|best| path > *best) {
            newest = Some(path);
        }
    }
    Ok(newest)
}

impl SnapshotStore for SnapshotFileAdapter {
    fn save_scan(&self, snapshot: &ScanSnapshot) -> Result<String, PortError> {
        let name = format!("scan-{}.json", utc_file_stamp(snapshot.taken_at));
        Ok(save(&self.scans, name, snapshot)?)
    }

    fn newest_scan(&self) -> Result<Option<ScanSnapshot>, PortError> {
        match newest_scan_file(&self.scans)? {
            Some(path) => Ok(Some(load(&path)?)),
            None => Ok(None),
        }
    }

    fn save_plan(&self, plan: &CleanupPlan) -> Result<String, PortError> {
        let name = format!("plan-{}.json", utc_file_stamp(plan.made_at));
        Ok(save(&self.plans, name, plan)?)
    }

    fn load_plan(&self, path: &str) -> Result<CleanupPlan, PortError> {
        Ok(load(Path::new(path))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::test_dir::TestDir;

    fn scan(taken_at: i64) -> ScanSnapshot {
        ScanSnapshot {
            account: "octo".into(),
            taken_at,
            ..ScanSnapshot::default()
        }
    }

    #[test]
    fn the_newest_saved_scan_comes_back_and_no_scan_means_none() {
        let dir = TestDir::new("snapshots");
        let store = SnapshotFileAdapter::new(dir.path());
        assert_eq!(store.newest_scan().unwrap(), None);
        store.save_scan(&scan(1_789_057_984)).unwrap();
        let newer = store.save_scan(&scan(1_789_060_000)).unwrap();
        store.save_scan(&scan(1_700_000_000)).unwrap();
        assert!(newer.ends_with("scans/scan-2026-09-10T17-06-40Z.json"));
        assert_eq!(store.newest_scan().unwrap(), Some(scan(1_789_060_000)));
    }

    #[test]
    fn a_plan_round_trips_through_its_file_and_an_unknown_key_is_refused() {
        let dir = TestDir::new("plans");
        let store = SnapshotFileAdapter::new(dir.path());
        let plan = CleanupPlan {
            account: "octo".into(),
            scan_taken_at: 5,
            made_at: 1_789_057_984,
            entries: vec![],
        };
        let path = store.save_plan(&plan).unwrap();
        assert!(path.ends_with("plans/plan-2026-09-10T16-33-04Z.json"));
        assert_eq!(store.load_plan(&path).unwrap(), plan);

        let with_extra_key =
            std::fs::read_to_string(&path)
                .unwrap()
                .replacen('{', r#"{"force":true,"#, 1);
        let edited = dir.write("edited.json", &with_extra_key);
        let error = store.load_plan(&edited.display().to_string()).unwrap_err();
        let chain = ghc_core::util::error_chain(&*error);
        assert!(chain.contains("unknown field `force`"), "{chain}");
        let missing = store.load_plan("/nowhere/plan.json").unwrap_err();
        assert!(missing.to_string().contains("reading /nowhere/plan.json"));
    }
}
