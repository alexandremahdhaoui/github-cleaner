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

use anyhow::{bail, Context, Result};
use ghc_core::types::{CleanRule, Policy};
use serde::Deserialize;

const CONFIG_RELATIVE_PATH: &str = ".config/github-cleaner/config.json";

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireConfig {
    #[serde(default)]
    pin_files: Vec<PathBuf>,
    #[serde(default)]
    rules: Vec<CleanRule>,
}

#[derive(Debug, Default)]
pub struct Config {
    pub policy: Policy,
    pub pin_files: Vec<PathBuf>,
}

pub fn config_path(home: &Path) -> PathBuf {
    home.join(CONFIG_RELATIVE_PATH)
}

pub fn load_config(path: &Path) -> Result<Config> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Config::default()),
        Err(error) => {
            return Err(error).with_context(|| format!("reading {}", path.display()));
        }
    };
    let wire: WireConfig =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    if let Some(relative) = wire.pin_files.iter().find(|file| !file.is_absolute()) {
        bail!(
            "refusing the pin file {} in {}: a pin file path is absolute",
            relative.display(),
            path.display()
        );
    }
    let policy = Policy::new(wire.rules)
        .with_context(|| format!("checking the rules of {}", path.display()))?;
    Ok(Config {
        policy,
        pin_files: wire.pin_files,
    })
}

#[cfg(test)]
mod tests {
    use ghc_core::types::Kind;

    use super::*;
    use crate::adapter::test_dir::TestDir;

    fn load(text: &str) -> Result<Config> {
        let dir = TestDir::new("config");
        load_config(&dir.write("config.json", text))
    }

    #[test]
    fn a_missing_config_holds_no_rule_so_nothing_can_be_cleaned() {
        let dir = TestDir::new("config-missing");
        let config = load_config(&dir.path().join("none.json")).unwrap();
        assert!(config.policy.rules().is_empty());
        assert!(config.pin_files.is_empty());
    }

    #[test]
    fn the_config_declares_pin_files_and_one_rule_per_kind_and_place() {
        let config = load(
            r#"{"pin_files":["/work/versions.yaml"],
                "rules":[{"kind":"release","in":"my-repo","max_age_days":90,"keep_newest":5},
                         {"kind":"image","in":"my-image","max_age_days":60,"keep_newest":10},
                         {"kind":"actions_cache","in":"my-repo","max_age_days":7,"keep_newest":1},
                         {"kind":"actions_artifact","in":"my-repo","max_age_days":7,"keep_newest":1}]}"#,
        )
        .unwrap();
        assert_eq!(config.pin_files, vec![PathBuf::from("/work/versions.yaml")]);
        let rule = config.policy.rule_for(Kind::Image, "my-image").unwrap();
        assert_eq!((rule.max_age_days, rule.keep_newest), (60, 10));
        assert_eq!(config.policy.rules().len(), 4);
    }

    #[test]
    fn a_config_that_could_delete_by_mistake_is_refused_by_name() {
        let rows = [
            ("not json", "parsing"),
            (r#"{"rule":[]}"#, "unknown field `rule`"),
            (
                r#"{"rules":[{"kind":"release","in":"tool","max_age_days":90}]}"#,
                "missing field `keep_newest`",
            ),
            (
                r#"{"rules":[{"kind":"release","in":"tool","keep_newest":5}]}"#,
                "missing field `max_age_days`",
            ),
            (
                r#"{"rules":[{"kind":"release","in":"tool","max_age_days":90,"keep_newest":0}]}"#,
                "keep_newest 0",
            ),
            (
                r#"{"rules":[{"kind":"release","in":"tool","max_age_days":0,"keep_newest":5}]}"#,
                "max_age_days 0",
            ),
            (
                r#"{"rules":[{"kind":"release","in":"tool","max_age_days":-1,"keep_newest":5}]}"#,
                "invalid value",
            ),
            (
                r#"{"rules":[{"kind":"repo","in":"tool","max_age_days":90,"keep_newest":5}]}"#,
                "unknown variant `repo`",
            ),
            (
                r#"{"rules":[{"kind":"release","in":"tool","max_age_days":90,"keep_newest":5,"force":true}]}"#,
                "unknown field `force`",
            ),
            (
                r#"{"pin_files":["forge-factory.yaml"]}"#,
                "a pin file path is absolute",
            ),
        ];
        for (text, expected) in rows {
            let error = format!("{:#}", load(text).unwrap_err());
            assert!(error.contains(expected), "{text} gave {error}");
            assert!(error.contains("config.json"), "{text} gave {error}");
        }
    }
}
