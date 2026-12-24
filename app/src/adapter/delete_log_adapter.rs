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

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Context;
use ghc_core::port::{DeleteLog, PortError};
use ghc_core::types::DeleteRecord;

const STATE_RELATIVE_PATH: &str = ".local/state/github-cleaner";
const LOG_FILE: &str = "deleted.jsonl";

pub fn state_dir(home: &Path) -> PathBuf {
    home.join(STATE_RELATIVE_PATH)
}

pub struct DeleteLogAdapter {
    path: PathBuf,
}

impl DeleteLogAdapter {
    pub fn new(state_dir: &Path) -> Self {
        Self {
            path: state_dir.join(LOG_FILE),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl DeleteLog for DeleteLogAdapter {
    fn record(&self, record: &DeleteRecord) -> Result<(), PortError> {
        let line = serde_json::to_string(record).context("encoding a delete record")?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .with_context(|| format!("opening {}", self.path.display()))?;
        writeln!(file, "{line}").with_context(|| format!("writing {}", self.path.display()))?;
        file.sync_all()
            .with_context(|| format!("syncing {}", self.path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use ghc_core::types::{Kind, Removal, StoredItem};

    use super::*;
    use crate::adapter::test_dir::TestDir;

    fn record(id: u64, outcome: Removal) -> DeleteRecord {
        DeleteRecord {
            time: 1_789_057_984,
            account: "octo".into(),
            outcome,
            item: StoredItem {
                kind: Kind::Release,
                place: "tool".into(),
                id,
                name: "v1".into(),
                bytes: Some(10),
                created_at: 5,
                tags: vec!["v1".into()],
                parts: vec![],
                blobs: vec![],
                latest: false,
            },
        }
    }

    #[test]
    fn every_delete_adds_one_line_with_the_whole_item_and_keeps_the_older_lines() {
        let dir = TestDir::new("delete-log");
        let log = DeleteLogAdapter::new(&dir.path().join("state"));
        log.record(&record(1, Removal::Deleted)).unwrap();
        log.record(&record(2, Removal::Gone)).unwrap();
        let text = std::fs::read_to_string(log.path()).unwrap();
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["outcome"], "deleted");
        assert_eq!(lines[0]["item"]["id"], 1);
        assert_eq!(lines[0]["item"]["tags"][0], "v1");
        assert_eq!(lines[1]["outcome"], "gone");
        assert_eq!(lines[1]["account"], "octo");
    }

    #[test]
    fn a_log_that_cannot_be_written_is_an_error() {
        let dir = TestDir::new("delete-log-blocked");
        let blocker = dir.write("state", "a file where the folder should be");
        let error = DeleteLogAdapter::new(&blocker)
            .record(&record(1, Removal::Deleted))
            .unwrap_err();
        assert!(error.to_string().contains("creating"));
    }
}
