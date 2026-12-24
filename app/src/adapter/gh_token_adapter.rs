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

use std::process::Command;

use anyhow::{bail, Context, Result};

pub fn gh_token() -> Result<String> {
    let output = Command::new("gh")
        .args(["auth", "token"])
        .output()
        .context("running gh auth token, which needs the GitHub CLI on PATH")?;
    if !output.status.success() {
        bail!(
            "gh auth token failed: {}. Run gh auth login first",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let token = String::from_utf8(output.stdout)
        .context("reading the token gh printed")?
        .trim()
        .to_string();
    if token.is_empty() {
        bail!("gh auth token printed nothing. Run gh auth login first");
    }
    Ok(token)
}
