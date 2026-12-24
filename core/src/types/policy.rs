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

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::Kind;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CleanRule {
    pub kind: Kind,
    #[serde(rename = "in")]
    pub place: String,
    pub max_age_days: u32,
    pub keep_newest: u32,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PolicyError {
    #[error(
        "the rule for the {kind} of {place} has keep_newest 0. A rule keeps the newest 1 or more"
    )]
    KeepsNothing { kind: &'static str, place: String },
    #[error("the rule for the {kind} of {place} has max_age_days 0. A rule needs an age of 1 day or more")]
    NoAge { kind: &'static str, place: String },
    #[error("two rules name the {kind} of {place}. One rule covers one kind in one place")]
    Duplicate { kind: &'static str, place: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Policy {
    rules: Vec<CleanRule>,
}

impl Policy {
    pub fn new(rules: Vec<CleanRule>) -> Result<Self, PolicyError> {
        for (index, rule) in rules.iter().enumerate() {
            let kind = rule.kind.label();
            let place = rule.place.clone();
            if rule.keep_newest == 0 {
                return Err(PolicyError::KeepsNothing { kind, place });
            }
            if rule.max_age_days == 0 {
                return Err(PolicyError::NoAge { kind, place });
            }
            let twice = rules[..index]
                .iter()
                .any(|other| other.kind == rule.kind && other.place == rule.place);
            if twice {
                return Err(PolicyError::Duplicate { kind, place });
            }
        }
        Ok(Self { rules })
    }

    pub fn rule_for(&self, kind: Kind, place: &str) -> Option<&CleanRule> {
        self.rules
            .iter()
            .find(|rule| rule.kind == kind && rule.place == place)
    }

    pub fn rules(&self) -> &[CleanRule] {
        &self.rules
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(kind: Kind, place: &str, max_age_days: u32, keep_newest: u32) -> CleanRule {
        CleanRule {
            kind,
            place: place.into(),
            max_age_days,
            keep_newest,
        }
    }

    #[test]
    fn a_rule_is_found_by_its_kind_and_its_place_only() {
        let policy = Policy::new(vec![rule(Kind::Release, "tool", 90, 5)]).unwrap();
        assert_eq!(
            policy.rule_for(Kind::Release, "tool").unwrap().keep_newest,
            5
        );
        assert!(policy.rule_for(Kind::Image, "tool").is_none());
        assert!(policy.rule_for(Kind::Release, "other").is_none());
    }

    #[test]
    fn a_rule_that_keeps_nothing_or_has_no_age_or_comes_twice_is_refused_by_name() {
        assert_eq!(
            Policy::new(vec![rule(Kind::Release, "tool", 90, 0)]),
            Err(PolicyError::KeepsNothing {
                kind: "releases",
                place: "tool".into()
            })
        );
        assert_eq!(
            Policy::new(vec![rule(Kind::Image, "tool", 0, 3)]),
            Err(PolicyError::NoAge {
                kind: "image versions",
                place: "tool".into()
            })
        );
        assert_eq!(
            Policy::new(vec![
                rule(Kind::Release, "tool", 90, 5),
                rule(Kind::Release, "tool", 30, 2)
            ]),
            Err(PolicyError::Duplicate {
                kind: "releases",
                place: "tool".into()
            })
        );
    }
}
