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
